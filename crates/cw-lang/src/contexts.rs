//! A smoothed model ([`crate::kneser_ney`]) as a machine for [`crate::chartable::CharTable`]: its states are the contexts that the
//! model knows, and a text is in the state of its longest end that is one.

use crate::error::LangError;
use crate::kneser_ney::KneserNey;
use cw_core::token::SPACE;
use std::collections::BTreeMap;

/// Most states: the number of a state and a token share 32 bits.
const MOST: usize = 1 << 26;

/// A context.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Context {
    /// A bit for every token that the model has seen after it.
    seen: u64,
    /// The entry of the first of them; the others follow in the order of the tokens.
    first: u32,
    /// The longest shorter end of it that is a context, too.
    shorter: u32,
    /// What that one gives to the tokens that are not seen here.
    share: f32,
}

/// The contexts of a model, the empty one first, and what follows them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Contexts {
    context: Vec<Context>,
    /// `P(token | context)` of every entry, and the context after the token.
    p: Vec<f32>,
    next: Vec<u32>,
}

/// The entries of a context while the machine is built: the tokens in ascending order, and `P` where the model has it.
type Entries = Vec<(u8, Option<f32>)>;

/// The key of a packed context after one more token.
fn longer(key: u64, token: u8) -> u64 {
    key << 6 | u64::from(token)
}

impl Contexts {
    /// The machine of a model. A context whose start the model does not know after dropping rare n-grams gets one that changes no
    /// probability, so that the machine finds it.
    pub(crate) fn new(model: &KneserNey) -> Result<Contexts, LangError> {
        let mut known: BTreeMap<(usize, u64), (f32, Entries)> = model
            .contexts()
            .map(|(len, key, share, (tokens, ln_p))| {
                let entry = |(t, p): (&u8, &f32)| (*t, Some(p.exp()));
                let entries = tokens.iter().zip(ln_p).map(entry).collect();
                ((len, key), (share.exp(), entries))
            })
            .collect();
        for len in (1..model.order()).rev() {
            let ends: Vec<u64> = known
                .range((len, 0)..(len + 1, 0))
                .map(|(k, _)| k.1)
                .collect();
            for key in ends {
                let start = known.entry((len - 1, key >> 6));
                let entries = &mut start.or_insert((1.0, Vec::new())).1;
                let token = (key & 63) as u8;
                if let Err(at) = entries.binary_search_by_key(&token, |e| e.0) {
                    entries.insert(at, (token, None));
                }
            }
        }
        if known.len() > MOST {
            return Err(LangError::Invalid("too many contexts".into()));
        }
        let keys: Vec<(usize, u64)> = known.keys().copied().collect();
        let state = |len: usize, key: u64| keys.binary_search(&(len, key)).ok().map(|i| i as u32);
        let mut x = Contexts {
            context: Vec::with_capacity(keys.len()),
            p: Vec::new(),
            next: Vec::new(),
        };
        // the shorter contexts come first: everything they tell is known when a longer one asks
        for ((len, key), (share, entries)) in known {
            let shorter = match (len, key as u8 & 63) {
                (0 | 1, _) => 0,
                (_, last) => {
                    let start = state(len - 1, key >> 6).unwrap_or(0);
                    x.then(x.context[start as usize].shorter, last)
                }
            };
            let mut context = Context {
                seen: 0,
                first: x.p.len() as u32,
                shorter,
                share,
            };
            for (token, p) in entries {
                let (own, after) = match len {
                    0 => (0.0, 0),
                    _ => (share * x.p(shorter, token), x.then(shorter, token)),
                };
                x.p.push(p.unwrap_or(own));
                x.next
                    .push(state(len + 1, longer(key, token)).unwrap_or(after));
                context.seen |= 1 << token;
            }
            x.context.push(context);
        }
        Ok(x)
    }

    /// The state at the start of a transmission: after a space.
    pub(crate) fn start(&self) -> u32 {
        self.then(0, SPACE)
    }

    /// The entry of a token after a state and the share of it: that of the longest end after which the model has seen the token. `None` for
    /// one that it has never seen.
    #[inline]
    fn find(&self, mut state: u32, token: u8) -> Option<(f32, usize)> {
        let bit = 1u64 << (token & 63);
        let mut share = 1.0;
        loop {
            let c = &self.context[state as usize];
            if c.seen & bit != 0 {
                let before = (c.seen & (bit - 1)).count_ones();
                return Some((share, (c.first + before) as usize));
            }
            if state == 0 {
                return None;
            }
            share *= c.share;
            state = c.shorter;
        }
    }

    /// `P(token | state)`.
    #[inline]
    pub(crate) fn p(&self, state: u32, token: u8) -> f32 {
        self.find(state, token)
            .map_or(0.0, |(share, i)| share * self.p[i])
    }

    /// The state after one more token.
    #[inline]
    pub(crate) fn then(&self, state: u32, token: u8) -> u32 {
        self.find(state, token).map_or(0, |(_, i)| self.next[i])
    }

    /// `P(token | state)` and the state after the token.
    #[inline]
    pub(crate) fn step(&self, state: u32, token: u8) -> (f32, u32) {
        self.find(state, token)
            .map_or((0.0, 0), |(share, i)| (share * self.p[i], self.next[i]))
    }
}

#[cfg(test)]
mod tests {
    use crate::ngram::NgramModel;
    use crate::CharTable;
    use cw_core::rng::Rng;
    use cw_core::token::encode;

    /// Texts of a few words that repeat.
    fn texts(n: usize, rng: &mut Rng) -> Vec<Vec<u8>> {
        const WORDS: [&str; 10] = [
            "THE", "THEN", "HEN", "RIG", "RIGHT", "NAME", "IS", "HIS", "73", "ANTENNA",
        ];
        let mut text = || {
            let words: Vec<&str> = (0..6).map(|_| *rng.pick(&WORDS)).collect();
            encode(&words.join(" ")).unwrap()
        };
        (0..n).map(|_| text()).collect()
    }

    #[test]
    fn the_machine_gives_the_probabilities_of_the_model() {
        let mut rng = Rng::from_seed(5);
        for (order, least) in [
            (1, vec![]),
            (2, vec![]),
            (4, vec![1, 1, 2]),
            (6, vec![1, 1, 1, 1, 2, 2]),
            (6, vec![1, 1, 3, 1, 1, 1]),
        ] {
            let known = texts(40, &mut rng);
            let model = NgramModel::kneser_ney(&known, order, &least).unwrap();
            let table = CharTable::smoothed(&model, 0.0).unwrap();
            for mut text in texts(6, &mut rng) {
                // letters that are not in the model, too
                for _ in 0..4 {
                    let at = rng.int_range(0, text.len() as i64) as usize;
                    text[at] = rng.int_range(1, 48) as u8;
                }
                let mut h = table.start();
                for (i, &t) in text.iter().enumerate() {
                    for c in 1..=47 {
                        let want = model.log_score(&text[..i], c).max(1e-9f32.ln());
                        let got = table.ln_p(h, c);
                        assert!((got - want).abs() < 1e-3, "{order} {i} {c}: {got} {want}");
                    }
                    let (p, next) = table.step(h, t);
                    assert_eq!((p.ln(), next), (table.ln_p(h, t), table.then(h, t)));
                    assert_eq!(next.last(), t);
                    h = next;
                }
            }
        }
    }
}
