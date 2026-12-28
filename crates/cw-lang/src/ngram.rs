//! Character n-gram model: counts with stupid backoff (file version 1, T8.2) or ready
//! probabilities with Kneser-Ney smoothing (file version 2, T48.11).

use crate::beam::Scorer;
use crate::contexts::Contexts;
use crate::kneser_ney::KneserNey;
use cw_core::consts::VOCAB;
use cw_core::token::SPACE;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Order of a count model: histories of up to 3 tokens.
pub const ORDER: usize = 4;
/// Factor of stupid backoff.
const BACKOFF: f32 = 0.4;
/// File version of a count model.
const VERSION: u32 = 1;
/// File version of a smoothed model.
const VERSION_SMOOTHED: u32 = 2;

use crate::error::LangError;

/// A character n-gram model.
///
/// A count model ([`NgramModel::new`], [`NgramModel::train`]) holds counts of n-grams
/// (`levels[n-1]` holds the n-grams) and of contexts (`ctx[m]` holds how often an m-token history
/// was followed by a token; `ctx[0]` is empty, the total is `total`), the tokens packed by `pack`. A smoothed model
/// ([`NgramModel::kneser_ney`]) holds probabilities instead and no counts.
#[derive(Clone, Debug, PartialEq)]
pub struct NgramModel {
    /// Number of training tokens (targets).
    pub total: u64,
    levels: Vec<BTreeMap<u32, u32>>,
    ctx: Vec<BTreeMap<u32, u32>>,
    smoothed: Option<KneserNey>,
}

/// The file: `counts` and `ctx` in version 1, `contexts` in version 2.
#[derive(Serialize, Deserialize)]
struct Stored {
    version: u32,
    order: usize,
    vocab: usize,
    total: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    counts: Vec<BTreeMap<String, u32>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    ctx: Vec<BTreeMap<String, u32>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    contexts: Vec<BTreeMap<String, String>>,
}

/// Up to four tokens as one number, the first in the highest byte. The n-grams of one map have the same length, so the
/// numbers are ordered as the token sequences are, and a lookup needs no allocation.
fn pack(tokens: &[u8]) -> u32 {
    tokens.iter().fold(0, |k, &t| (k << 8) | u32::from(t))
}

/// The file's key of `n` packed tokens.
fn key(packed: u32, n: usize) -> String {
    packed.to_be_bytes()[ORDER - n..]
        .iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

fn parse_key(s: &str) -> Result<Vec<u8>, LangError> {
    if s.is_empty() {
        return Ok(Vec::new());
    }
    s.split('.')
        .map(|t| {
            t.parse::<u8>()
                .map_err(|_| LangError::Invalid(format!("bad key '{s}'")))
        })
        .collect()
}

impl Default for NgramModel {
    fn default() -> Self {
        Self::new()
    }
}

impl NgramModel {
    /// An empty count model.
    pub fn new() -> Self {
        NgramModel {
            total: 0,
            levels: vec![BTreeMap::new(); ORDER],
            ctx: vec![BTreeMap::new(); ORDER],
            smoothed: None,
        }
    }

    /// A smoothed model of `order` (1 to 8): interpolated modified Kneser-Ney, estimated from
    /// `texts`, each starting after a space. N-grams of `n` tokens seen fewer than
    /// `min_counts[n - 1]` times are not stored (no entry: all are); their share goes to the
    /// shorter context. `P(. | history)` sums to 1 over the tokens 1..`VOCAB`.
    pub fn kneser_ney(
        texts: &[Vec<u8>],
        order: usize,
        min_counts: &[u32],
    ) -> Result<Self, LangError> {
        Ok(NgramModel {
            total: texts.iter().map(|t| t.len() as u64).sum(),
            levels: Vec::new(),
            ctx: Vec::new(),
            smoothed: Some(KneserNey::estimate(texts, order, min_counts)?),
        })
    }

    /// Order of the model: a score depends on the last `order - 1` tokens of the history.
    pub fn order(&self) -> usize {
        self.smoothed.as_ref().map_or(ORDER, KneserNey::order)
    }

    /// Adds a token stream to a count model. The stream starts after a history of spaces ("the
    /// start of a transmission is a space"); only the stream's own tokens are targets. A smoothed
    /// model holds no counts, so it stays as it is.
    pub fn train(&mut self, tokens: &[u8]) {
        if self.smoothed.is_some() {
            return;
        }
        let mut padded = vec![SPACE; ORDER - 1];
        padded.extend_from_slice(tokens);
        for i in ORDER - 1..padded.len() {
            self.total += 1;
            for n in 1..=ORDER {
                *self.levels[n - 1]
                    .entry(pack(&padded[i + 1 - n..=i]))
                    .or_insert(0) += 1;
            }
            for m in 1..ORDER {
                *self.ctx[m].entry(pack(&padded[i - m..i])).or_insert(0) += 1;
            }
        }
    }

    /// Drops the n-grams of a count model seen once at levels 3 and 4 (their contexts keep the
    /// full counts, so every stored value stays at most 1).
    pub fn prune(&mut self) {
        for lvl in self.levels.iter_mut().skip(2) {
            lvl.retain(|_, &mut c| c > 1);
        }
    }

    /// Whether the model holds counts (a smoothed one does not).
    pub(crate) fn has_counts(&self) -> bool {
        self.smoothed.is_none()
    }

    /// A smoothed model as a machine; `None` for a model of counts.
    pub(crate) fn contexts(&self) -> Option<Result<Contexts, LangError>> {
        self.smoothed.as_ref().map(Contexts::new)
    }

    /// The stored n-grams of `n` tokens, packed (eight bits a token), with their counts, in order.
    pub(crate) fn counted(&self, n: usize) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.levels
            .get(n.wrapping_sub(1))
            .into_iter()
            .flatten()
            .map(|(&k, &c)| (k, c))
    }

    fn count(&self, ngram: &[u8]) -> u32 {
        self.levels[ngram.len() - 1]
            .get(&pack(ngram))
            .copied()
            .unwrap_or(0)
    }

    /// Score `S(c | history)`: the probability in a smoothed model, stupid backoff (not a
    /// probability distribution) in a count model.
    ///
    /// The transmission starts after a space, so the history is `[space] + history` and only its
    /// last `order - 1` tokens matter. A shorter history is looked up at the longest level that
    /// exists, without a backoff penalty for the levels it cannot have.
    pub fn score(&self, history: &[u8], c: u8) -> f32 {
        if let Some(m) = &self.smoothed {
            return m.log_prob(history, c).exp();
        }
        const H: usize = ORDER - 1;
        let mut full = [SPACE; H];
        let known = history.len().min(H);
        full[H - known..].copy_from_slice(&history[history.len() - known..]);
        let h = &full[H - (known + 1).min(H)..];
        let stored = |map: &BTreeMap<u32, u32>, k: u32| map.get(&k).copied().unwrap_or(0);
        let mut factor = 1.0f32;
        for start in 0..h.len() {
            let hist = &h[start..];
            let packed = pack(hist);
            let n = stored(&self.levels[hist.len()], (packed << 8) | u32::from(c));
            if n > 0 {
                // a model written by `to_json` always has n <= count(h); `max` only keeps a
                // damaged file from dividing by zero
                let denom = stored(&self.ctx[hist.len()], packed).max(n);
                return factor * n as f32 / denom as f32;
            }
            factor *= BACKOFF;
        }
        factor * (self.count(&[c]) as f32 + 1.0) / (self.total as f32 + VOCAB as f32)
    }

    /// `ln S(c | history)`.
    pub fn log_score(&self, history: &[u8], c: u8) -> f32 {
        match &self.smoothed {
            Some(m) => m.log_prob(history, c),
            None => self.score(history, c).ln(),
        }
    }

    /// Total log score of a token sequence started after spaces.
    pub fn sequence_log_score(&self, tokens: &[u8]) -> f32 {
        (0..tokens.len())
            .map(|i| self.log_score(&tokens[..i], tokens[i]))
            .sum()
    }

    /// Number of stored n-grams over all levels.
    pub fn n_grams(&self) -> usize {
        match &self.smoothed {
            Some(m) => m.n_grams(),
            None => self.levels.iter().map(BTreeMap::len).sum(),
        }
    }

    /// JSON text of the model (deterministic: keys are ordered).
    pub fn to_json(&self) -> Result<String, LangError> {
        // `first`: how many tokens the keys of the first map have
        let conv = |v: &[BTreeMap<u32, u32>], first: usize| -> Vec<BTreeMap<String, u32>> {
            v.iter()
                .enumerate()
                .map(|(i, m)| m.iter().map(|(&k, &c)| (key(k, i + first), c)).collect())
                .collect()
        };
        let stored = Stored {
            version: match self.smoothed {
                Some(_) => VERSION_SMOOTHED,
                None => VERSION,
            },
            order: self.order(),
            vocab: VOCAB,
            total: self.total,
            counts: conv(&self.levels, 1),
            ctx: conv(&self.ctx, 0),
            contexts: self
                .smoothed
                .as_ref()
                .map_or(Vec::new(), KneserNey::to_stored),
        };
        serde_json::to_string(&stored).map_err(|e| LangError::Invalid(e.to_string()))
    }

    /// Parses the JSON text of a model.
    pub fn from_json(text: &str) -> Result<Self, LangError> {
        let st: Stored =
            serde_json::from_str(text).map_err(|e| LangError::Invalid(e.to_string()))?;
        let known = match st.version {
            VERSION => st.order == ORDER,
            VERSION_SMOOTHED => st.order == st.contexts.len(),
            _ => false,
        };
        if !known || st.vocab != VOCAB {
            return Err(LangError::Invalid(format!(
                "version {} / order {} / vocabulary {} is not supported",
                st.version, st.order, st.vocab
            )));
        }
        if st.version == VERSION_SMOOTHED {
            return Ok(NgramModel {
                total: st.total,
                levels: Vec::new(),
                ctx: Vec::new(),
                smoothed: Some(KneserNey::from_stored(&st.contexts)?),
            });
        }
        if st.counts.len() != ORDER || st.ctx.len() != ORDER {
            return Err(LangError::Invalid("wrong number of levels".into()));
        }
        // `first`: how many tokens the keys of the first map must have
        let conv = |v: Vec<BTreeMap<String, u32>>, first: usize, wrong_length: &str| {
            v.into_iter()
                .enumerate()
                .map(|(i, m)| {
                    m.into_iter()
                        .map(|(k, c)| {
                            let tokens = parse_key(&k)?;
                            if tokens.len() != i + first {
                                return Err(LangError::Invalid(wrong_length.into()));
                            }
                            if tokens.iter().any(|&t| usize::from(t) >= VOCAB) {
                                return Err(LangError::Invalid(
                                    "a token id is outside the vocabulary".into(),
                                ));
                            }
                            Ok((pack(&tokens), c))
                        })
                        .collect::<Result<BTreeMap<u32, u32>, LangError>>()
                })
                .collect::<Result<Vec<_>, LangError>>()
        };
        Ok(NgramModel {
            total: st.total,
            levels: conv(st.counts, 1, "an n-gram has the wrong length")?,
            ctx: conv(st.ctx, 0, "a context has the wrong length")?,
            smoothed: None,
        })
    }

    /// Writes the model to a file.
    pub fn save(&self, path: &Path) -> Result<(), LangError> {
        std::fs::write(path, self.to_json()?)?;
        Ok(())
    }

    /// Reads a model from a file.
    pub fn load(path: &Path) -> Result<Self, LangError> {
        let text = cw_core::limits::read_text_capped(path, cw_core::limits::MAX_TEXT_FILE_BYTES)?;
        Self::from_json(&text)
    }
}

/// Scores hypotheses with an n-gram model: `extend = weight * ln S(next | history)`.
pub struct NgramScorer {
    /// The model.
    pub lm: NgramModel,
    /// Weight of the language model against the acoustic one (tuned; start 0.3).
    pub weight: f32,
}

impl Scorer for NgramScorer {
    fn extend(&self, prefix: &[u8], next: u8) -> f32 {
        self.weight * self.lm.log_score(prefix, next)
    }

    fn finish(&self, _prefix: &[u8]) -> f32 {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn trained(text: &str) -> NgramModel {
        let mut m = NgramModel::new();
        m.train(&encode(text).unwrap());
        m
    }

    #[test]
    fn micro_corpus_prefers_what_it_has_seen() {
        let m = trained("AB AB AB");
        let (a, b, c) = (
            encode("A").unwrap()[0],
            encode("B").unwrap()[0],
            encode("C").unwrap()[0],
        );
        assert!(m.score(&[a], b) > m.score(&[a], c));
        // seen: B always follows A
        assert!((m.score(&[SPACE, a], b) - 1.0).abs() < 1e-6);
        // every value is in (0, 1]
        for tok in 1..VOCAB as u8 {
            for h in [vec![], vec![a], vec![a, b], vec![b, SPACE, a]] {
                let s = m.score(&h, tok);
                assert!(s > 0.0 && s <= 1.0, "S({tok} | {h:?}) = {s}");
            }
        }
    }

    #[test]
    fn backoff_and_unigram_formulas() {
        let m = trained("AB AB AB");
        let c = encode("C").unwrap()[0];
        let a = encode("A").unwrap()[0];
        let b = encode("B").unwrap()[0];
        // C was never seen: with a full 3-token history there are 3 levels to miss, then the
        // unigram (0 + 1) / (N + VOCAB)
        let want = BACKOFF.powi(3) / (m.total as f32 + VOCAB as f32);
        assert!((m.score(&[b, SPACE, a], c) - want).abs() < 1e-9);
        // a 1-token history is [space, A]: two levels to miss
        let want2 = BACKOFF.powi(2) / (m.total as f32 + VOCAB as f32);
        assert!((m.score(&[a], c) - want2).abs() < 1e-9);
        assert_eq!(m.total, 8);
        // (A, A) was never seen at any level: back off to the unigram of A,
        // (count(A) + 1) / (N + VOCAB), times 0.4 per missed level
        let want_a = BACKOFF.powi(2) * (m.count(&[a]) as f32 + 1.0) / (8.0 + VOCAB as f32);
        assert!((m.score(&[a], a) - want_a).abs() < 1e-9);
    }

    #[test]
    fn the_start_of_a_transmission_is_one_space() {
        let m = trained("AB AB AB");
        let a = encode("A").unwrap()[0];
        // an empty history means "after a space": no backoff penalty for the missing levels
        assert_eq!(m.score(&[], a), m.score(&[SPACE], a));
        // ... and A does follow the (padded) start in the stream, so this is a seen n-gram
        assert!(m.score(&[], a) > 0.5, "{}", m.score(&[], a));
        let b = encode("B").unwrap()[0];
        // a shorter history is not penalised against a full one: the same seen n-gram
        assert_eq!(m.score(&[a], b), m.score(&[SPACE, a], b));
        // only the last three tokens matter
        assert_eq!(m.score(&[b, b, b, SPACE, a], b), m.score(&[SPACE, a], b));
    }

    #[test]
    fn the_default_model_is_usable() {
        let mut m = NgramModel::default();
        m.train(&encode("AB").unwrap());
        assert_eq!(m, trained("AB"));
        // an untrained model scores by the unigram formula and does not panic
        let e = NgramModel::new();
        assert!((e.score(&[1, 2], 3) - BACKOFF.powi(3) / VOCAB as f32).abs() < 1e-9);
    }

    #[test]
    fn save_and_load_give_identical_scores() {
        let m = trained("CQ TEST SP9ABC 5NN 14 TU CQ TEST DL1XYZ 5NN 20 TU");
        let text = m.to_json().unwrap();
        let back = NgramModel::from_json(&text).unwrap();
        assert_eq!(back, m);
        assert_eq!(
            back.to_json().unwrap(),
            text,
            "serialisation is deterministic"
        );
        for h in [vec![], vec![5u8, 6], vec![SPACE, 9, 10, 11]] {
            for tok in 1..VOCAB as u8 {
                assert_eq!(m.score(&h, tok).to_bits(), back.score(&h, tok).to_bits());
            }
        }
        let path = cw_testkit::temp_dir().join(format!("cw-lm-{}.json", std::process::id()));
        m.save(&path).unwrap();
        assert_eq!(NgramModel::load(&path).unwrap(), m);
        std::fs::remove_file(&path).ok();
        assert!(NgramModel::load(&path).is_err());
    }

    fn smoothed() -> NgramModel {
        let texts: Vec<Vec<u8>> = ["CQ CQ DE SP9ABC K", "SP9ABC DE DL1XYZ GM = NAME IS HANS"]
            .iter()
            .map(|t| encode(t).unwrap())
            .collect();
        NgramModel::kneser_ney(&texts, 6, &[]).unwrap()
    }

    #[test]
    fn a_smoothed_model_saves_and_loads_with_identical_scores() {
        let m = smoothed();
        assert_eq!((m.order(), m.total), (6, 51));
        let text = m.to_json().unwrap();
        assert!(text.starts_with("{\"version\":2,\"order\":6,"), "{text}");
        assert!(!text.contains("\"counts\"") && !text.contains("\"ctx\""));
        let back = NgramModel::from_json(&text).unwrap();
        assert_eq!(back, m);
        assert_eq!(
            back.to_json().unwrap(),
            text,
            "serialisation is deterministic"
        );
        for h in ["", "D", "NAME ", "SP9ABC DE"] {
            let h = encode(h).unwrap();
            for tok in 1..VOCAB as u8 {
                assert_eq!(m.score(&h, tok).to_bits(), back.score(&h, tok).to_bits());
                assert!(m.score(&h, tok) > 0.0 && m.score(&h, tok) <= 1.0);
                assert!((m.score(&h, tok).ln() - m.log_score(&h, tok)).abs() < 1e-3);
            }
        }
        let sum = |t: &str| m.sequence_log_score(&encode(t).unwrap());
        assert!(sum("CQ DE SP9ABC") > sum("QC ED PS9CBA"));
    }

    #[test]
    fn a_smoothed_model_has_no_counts_to_change() {
        let mut m = smoothed();
        m.train(&encode("TEST").unwrap());
        m.prune();
        assert_eq!(m, smoothed());
        assert!(m.n_grams() > 100);
        assert_eq!(NgramModel::new().order(), ORDER);
    }

    #[test]
    fn a_smoothed_file_with_a_wrong_header_is_an_error() {
        let good = smoothed().to_json().unwrap();
        for (from, to) in [
            ("\"version\":2", "\"version\":1"),
            ("\"version\":2", "\"version\":3"),
            ("\"order\":6", "\"order\":5"),
            ("\"vocab\":49", "\"vocab\":48"),
            ("\"contexts\"", "\"other\""),
        ] {
            assert!(good.contains(from));
            assert!(
                NgramModel::from_json(&good.replacen(from, to, 1)).is_err(),
                "{from} -> {to}"
            );
        }
    }

    #[test]
    fn damaged_files_are_errors() {
        assert!(NgramModel::from_json("not json").is_err());
        assert!(NgramModel::from_json("{}").is_err());
        let good = trained("AB").to_json().unwrap();
        assert!(NgramModel::from_json(&good).is_ok());
        let replaced = |from: &str, to: &str| {
            assert!(good.contains(from), "{from} not in the model text");
            good.replacen(from, to, 1)
        };
        assert!(NgramModel::from_json(&replaced("\"version\":1", "\"version\":9")).is_err());
        // a key that is not a token list
        assert!(NgramModel::from_json(&replaced("\"1.2\"", "\"1.x\"")).is_err());
        // an n-gram of the wrong length at level 2
        assert!(NgramModel::from_json(&replaced("\"1.2\"", "\"1.2.3\"")).is_err());
        // a token id outside the vocabulary
        assert!(NgramModel::from_json(&replaced("\"1.2\"", "\"1.200\"")).is_err());
        // a context of the wrong length (the 2-token contexts are `ctx[2]`)
        let ctx_at = good.find("\"ctx\"").unwrap();
        let wrong_ctx = format!(
            "{}{}",
            &good[..ctx_at],
            good[ctx_at..].replacen("\"1.1\"", "\"1\"", 1)
        );
        assert!(NgramModel::from_json(&wrong_ctx).is_err());
        // a count too big for 32 bits
        assert!(NgramModel::from_json(&replaced("\"total\":2", "\"total\":-1")).is_err());
    }

    #[test]
    fn pruning_removes_singletons_at_levels_3_and_4_only() {
        let mut m = trained("ABCD ABCD ABCE");
        let before = m.n_grams();
        m.prune();
        assert!(m.n_grams() < before);
        assert!(m.levels[0..2].iter().all(|l| !l.is_empty()));
        assert!(m.levels[2..].iter().all(|l| l.values().all(|&c| c > 1)));
        // values still in (0, 1]
        let a = encode("A").unwrap()[0];
        for tok in 1..VOCAB as u8 {
            let s = m.score(&[a, SPACE, a], tok);
            assert!(s > 0.0 && s <= 1.0, "{s}");
        }
    }

    #[test]
    fn the_scorer_weights_the_log_score_and_finish_is_neutral() {
        let m = trained("AB AB AB");
        let a = encode("A").unwrap()[0];
        let b = encode("B").unwrap()[0];
        let sc = NgramScorer {
            lm: m.clone(),
            weight: 0.3,
        };
        assert!((sc.extend(&[a], b) - 0.3 * m.log_score(&[a], b)).abs() < 1e-9);
        assert!(sc.extend(&[a], b) > sc.extend(&[a], a));
        assert_eq!(sc.finish(&[a, b]), 0.0);
        assert!(sc.extend(&[a], b) <= 0.0);
    }
}
