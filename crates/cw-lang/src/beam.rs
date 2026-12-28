//! CTC prefix beam search (T8.1).
//!
//! Every prefix keeps two log-probabilities: `p_b` (the paths that end in a blank) and `p_nb`
//! (those that end in the prefix's last token). The context score of a prefix is the sum of
//! `Scorer::extend` over its tokens, computed once when the prefix is created.

use cw_core::consts::VOCAB;

const BLANK: usize = 0;
/// Tokens less likely than this (log-probability) in a frame are not considered in it.
const MIN_LOG_PROB: f32 = -9.0;
const NEG_INF: f32 = f32::NEG_INFINITY;

/// External scoring of hypotheses (language knowledge, callsign structure, ...).
pub trait Scorer: Send + Sync {
    /// Log-score increment for appending `next` to `prefix` (0.0 = neutral).
    fn extend(&self, prefix: &[u8], next: u8) -> f32;
    /// Log-score added when the hypothesis is finished.
    fn finish(&self, prefix: &[u8]) -> f32;
}

/// Log-probability of the token sequence `tokens` under `log_probs` (`T x VOCAB` log-softmax
/// rows), summed over all CTC paths (forward algorithm). `-inf` when the sequence cannot be
/// produced (for instance more repeats than frames allow).
pub fn ctc_log_prob(log_probs: &[f32], tokens: &[u8]) -> f32 {
    let rows: Vec<&[f32]> = log_probs
        .as_chunks::<VOCAB>()
        .0
        .iter()
        .map(|r| r.as_slice())
        .collect();
    // extended label sequence: blank, t1, blank, t2, ..., blank
    let mut ext: Vec<usize> = Vec::with_capacity(2 * tokens.len() + 1);
    ext.push(BLANK);
    for &t in tokens {
        ext.push(usize::from(t));
        ext.push(BLANK);
    }
    let n = ext.len();
    let mut alpha = vec![NEG_INF; n];
    let Some(first) = rows.first() else {
        return if tokens.is_empty() { 0.0 } else { NEG_INF };
    };
    alpha[0] = clean(first[BLANK]);
    if n > 1 {
        alpha[1] = clean(first[ext[1]]);
    }
    for row in &rows[1..] {
        let mut next = vec![NEG_INF; n];
        for s in 0..n {
            let mut a = alpha[s];
            if s >= 1 {
                a = lse(a, alpha[s - 1]);
            }
            // skipping a blank is allowed between two different tokens
            if s >= 2 && ext[s] != BLANK && ext[s] != ext[s - 2] {
                a = lse(a, alpha[s - 2]);
            }
            if a != NEG_INF {
                next[s] = a + clean(row[ext[s]]);
            }
        }
        alpha = next;
    }
    if n == 1 {
        alpha[0]
    } else {
        lse(alpha[n - 1], alpha[n - 2])
    }
}

/// The row in which each token of `tokens` begins on the best single CTC path through `log_probs` (`T x VOCAB` log-softmax rows). Empty when there
/// is no path.
pub fn ctc_places(log_probs: &[f32], tokens: &[u8]) -> Vec<usize> {
    let rows = log_probs.as_chunks::<VOCAB>().0;
    // the states as in `ctc_log_prob`: blank, t1, blank, t2, ..., blank
    let n = 2 * tokens.len() + 1;
    let label = |s: usize| match s % 2 {
        0 => BLANK,
        _ => usize::from(tokens[s / 2]),
    };
    let mut best = vec![NEG_INF; n];
    // how many states before this one the path was in the row before
    let mut steps = vec![0u8; rows.len() * n];
    for (t, row) in rows.iter().enumerate() {
        // from the last state on: the values of the row before are still there
        for s in (0..n).rev() {
            let (mut from, mut step) = match t {
                0 if s < 2 => (0.0, 0),
                0 => (NEG_INF, 0),
                _ => (best[s], 0),
            };
            if t > 0 && s >= 1 && best[s - 1] > from {
                (from, step) = (best[s - 1], 1);
            }
            let skips = s >= 2 && s % 2 == 1 && label(s) != label(s - 2);
            if t > 0 && skips && best[s - 2] > from {
                (from, step) = (best[s - 2], 2);
            }
            best[s] = from + clean(row[label(s)]);
            steps[t * n + s] = step;
        }
    }
    let last = n - 1;
    let mut s = match last > 0 && best[last - 1] > best[last] {
        true => last - 1,
        false => last,
    };
    if best[s] == NEG_INF {
        return Vec::new();
    }
    let mut out = vec![0; tokens.len()];
    for t in (0..rows.len()).rev() {
        if s % 2 == 1 {
            out[s / 2] = t;
        }
        s -= usize::from(steps[t * n + s]);
    }
    out
}

/// A scorer that never changes anything.
pub struct NullScorer;

impl Scorer for NullScorer {
    fn extend(&self, _prefix: &[u8], _next: u8) -> f32 {
        0.0
    }

    fn finish(&self, _prefix: &[u8]) -> f32 {
        0.0
    }
}

/// A bonus per token: every appended token (a character or a space) adds `per_token` to the
/// score, so longer hypotheses are preferred. Used to test whether a length bias helps the
/// revisions (T38.4); the engine adds it only when `length_bonus` is not zero.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LengthScorer {
    /// Log-score added for each appended token.
    pub per_token: f32,
}

impl Scorer for LengthScorer {
    fn extend(&self, _prefix: &[u8], _next: u8) -> f32 {
        self.per_token
    }

    fn finish(&self, _prefix: &[u8]) -> f32 {
        0.0
    }
}

/// One decoding hypothesis.
#[derive(Clone, Debug)]
pub struct Hypothesis {
    /// Token ids (no blanks, no CTC repeats).
    pub tokens: Vec<u8>,
    /// Log-probability of the token sequence under the acoustic model (all paths summed).
    pub log_am: f32,
    /// Total context score.
    pub log_ctx: f32,
}

impl Hypothesis {
    /// The score used for ranking: `log_am + log_ctx`.
    pub fn score(&self) -> f32 {
        self.log_am + self.log_ctx
    }
}

/// `ln(e^a + e^b)` that is safe for negative infinity.
fn lse(a: f32, b: f32) -> f32 {
    if a == NEG_INF {
        return b;
    }
    if b == NEG_INF {
        return a;
    }
    let m = a.max(b);
    m + ((a - m).exp() + (b - m).exp()).ln()
}

#[derive(Clone, Copy)]
struct Entry {
    p_b: f32,
    p_nb: f32,
    ctx: f32,
}

impl Entry {
    fn total(&self) -> f32 {
        lse(self.p_b, self.p_nb)
    }

    fn rank(&self) -> f32 {
        self.total() + self.ctx
    }
}

/// Probabilities of a frame; NaN and +infinity (never a log-probability) count as impossible.
fn clean(x: f32) -> f32 {
    if x.is_nan() || x == f32::INFINITY {
        NEG_INF
    } else {
        x
    }
}

/// Prefix beam search over `log_probs` (`T x VOCAB` log-softmax values, row-major).
///
/// Returns up to `n_best` hypotheses sorted by `log_am + log_ctx`, best first. `beam` is the
/// number of prefixes kept per frame (at least 1). A trailing partial row is ignored.
pub fn beam_search(
    log_probs: &[f32],
    beam: usize,
    n_best: usize,
    scorer: &dyn Scorer,
) -> Vec<Hypothesis> {
    let beam = beam.max(1);
    // the kept prefixes, sorted by their tokens: the order in which the paths are summed (and so the last bit of the
    // result) follows it
    let mut cur: Vec<(Vec<u8>, Entry)> = vec![(
        Vec::new(),
        Entry {
            p_b: 0.0,
            p_nb: NEG_INF,
            ctx: 0.0,
        },
    )];
    let mut child: Vec<usize> = Vec::new();
    let mut cands: Vec<Candidate> = Vec::new();
    for row in log_probs.as_chunks::<VOCAB>().0 {
        let lp = row.map(clean);
        // child[i * VOCAB + tok]: where the beam holds the prefix `cur[i] + tok` (NO_CHILD: nowhere)
        child.clear();
        child.resize(cur.len() * VOCAB, NO_CHILD);
        for (j, (tokens, _)) in cur.iter().enumerate() {
            if let Some((&tok, parent)) = tokens.split_last() {
                if let Ok(i) = cur.binary_search_by(|(t, _)| t.as_slice().cmp(parent)) {
                    child[i * VOCAB + usize::from(tok)] = j;
                }
            }
        }
        // the first `cur.len()` candidates are the prefixes of the beam themselves, the others are new prefixes; a new
        // prefix has one parent, so it comes up once
        cands.clear();
        cands.extend(cur.iter().enumerate().map(|(from, (_, e))| Candidate {
            rank: NEG_INF,
            from,
            tok: None,
            e: Entry {
                p_b: NEG_INF,
                p_nb: NEG_INF,
                ctx: e.ctx,
            },
        }));
        for (i, (prefix, e)) in cur.iter().enumerate() {
            let total = e.total();
            // blank: the prefix stays, now ending in a blank
            let same = &mut cands[i].e;
            same.p_b = lse(same.p_b, total + lp[BLANK]);
            for (c, &l) in lp.iter().enumerate().skip(1) {
                if l <= MIN_LOG_PROB {
                    continue;
                }
                let tok = c as u8;
                let p_nb = if prefix.last() == Some(&tok) {
                    // a repeat without a blank in between collapses into the same prefix
                    let same = &mut cands[i].e;
                    same.p_nb = lse(same.p_nb, e.p_nb + l);
                    // a repeat after a blank is a new token
                    e.p_b + l
                } else {
                    total + l
                };
                // a prefix the beam already holds keeps its stored context score; only a prefix new to the beam is scored
                match child[i * VOCAB + c] {
                    NO_CHILD => cands.push(Candidate {
                        rank: NEG_INF,
                        from: i,
                        tok: Some(tok),
                        e: Entry {
                            p_b: NEG_INF,
                            p_nb,
                            ctx: e.ctx + scorer.extend(prefix, tok),
                        },
                    }),
                    j => cands[j].e.p_nb = lse(cands[j].e.p_nb, p_nb),
                }
            }
        }
        for c in &mut cands {
            c.rank = c.e.rank();
        }
        // keep the best `beam` prefixes (ties broken by the prefix, so the result is stable)
        if cands.len() > beam {
            cands.select_nth_unstable_by(beam - 1, |a, b| {
                b.rank
                    .total_cmp(&a.rank)
                    .then_with(|| a.tokens(&cur).cmp(b.tokens(&cur)))
            });
            cands.truncate(beam);
        }
        let mut next: Vec<(Vec<u8>, Entry)> = cands
            .iter()
            .map(|c| {
                let prefix = &cur[c.from].0;
                let mut tokens = Vec::with_capacity(prefix.len() + 1);
                tokens.extend_from_slice(prefix);
                tokens.extend(c.tok);
                (tokens, c.e)
            })
            .collect();
        next.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        cur = next;
    }
    let mut out: Vec<Hypothesis> = cur
        .into_iter()
        .map(|(tokens, e)| {
            let log_ctx = e.ctx + scorer.finish(&tokens);
            Hypothesis {
                tokens,
                log_am: e.total(),
                log_ctx,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.score()
            .total_cmp(&a.score())
            .then_with(|| a.tokens.cmp(&b.tokens))
    });
    out.truncate(n_best);
    out
}

/// Marks a prefix that the beam does not hold.
const NO_CHILD: usize = usize::MAX;

/// A prefix that competes for a place in the beam: a kept one (`tok` is `None`) or a kept one with a token appended.
struct Candidate {
    rank: f32,
    from: usize,
    tok: Option<u8>,
    e: Entry,
}

impl Candidate {
    fn tokens<'a>(&'a self, cur: &'a [(Vec<u8>, Entry)]) -> impl Iterator<Item = &'a u8> {
        cur[self.from].0.iter().chain(self.tok.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::rng::Rng;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    /// A row with the given probabilities for the first tokens (the rest impossible).
    fn row(p: &[f64]) -> Vec<f32> {
        let mut r = vec![f32::NEG_INFINITY; VOCAB];
        for (i, &x) in p.iter().enumerate() {
            r[i] = x.ln() as f32;
        }
        r
    }

    /// The search as it was written first, with ordered maps of whole prefixes: the reference for the one above.
    fn beam_search_maps(
        log_probs: &[f32],
        beam: usize,
        n_best: usize,
        scorer: &dyn Scorer,
    ) -> Vec<Hypothesis> {
        let beam = beam.max(1);
        // ordered maps: the result must not depend on hash order
        let mut cur: BTreeMap<Vec<u8>, Entry> = BTreeMap::new();
        cur.insert(
            Vec::new(),
            Entry {
                p_b: 0.0,
                p_nb: NEG_INF,
                ctx: 0.0,
            },
        );
        for row in log_probs.as_chunks::<VOCAB>().0 {
            let lp: Vec<f32> = row.iter().map(|&x| clean(x)).collect();
            let mut next: BTreeMap<Vec<u8>, Entry> = BTreeMap::new();
            for (prefix, e) in &cur {
                let total = e.total();
                // blank: the prefix stays, now ending in a blank
                let n = next.entry(prefix.clone()).or_insert(Entry {
                    p_b: NEG_INF,
                    p_nb: NEG_INF,
                    ctx: e.ctx,
                });
                n.p_b = lse(n.p_b, total + lp[BLANK]);
                for (c, &l) in lp.iter().enumerate().skip(1) {
                    if l <= MIN_LOG_PROB {
                        continue;
                    }
                    let tok = c as u8;
                    if prefix.last() == Some(&tok) {
                        // a repeat without a blank in between collapses into the same prefix
                        if let Some(same) = next.get_mut(prefix) {
                            same.p_nb = lse(same.p_nb, e.p_nb + l);
                        }
                        // a repeat after a blank is a new token
                        extend_map(&mut next, &cur, prefix, tok, e.p_b + l, e.ctx, scorer);
                    } else {
                        extend_map(&mut next, &cur, prefix, tok, total + l, e.ctx, scorer);
                    }
                }
            }
            // keep the best `beam` prefixes (ties broken by the prefix, so the result is stable)
            let mut ranked: Vec<(Vec<u8>, Entry)> = next.into_iter().collect();
            ranked.sort_by(|a, b| {
                b.1.rank()
                    .total_cmp(&a.1.rank())
                    .then_with(|| a.0.cmp(&b.0))
            });
            ranked.truncate(beam);
            cur = ranked.into_iter().collect();
        }
        let mut out: Vec<Hypothesis> = cur
            .into_iter()
            .map(|(tokens, e)| {
                let log_ctx = e.ctx + scorer.finish(&tokens);
                Hypothesis {
                    tokens,
                    log_am: e.total(),
                    log_ctx,
                }
            })
            .collect();
        out.sort_by(|a, b| {
            b.score()
                .total_cmp(&a.score())
                .then_with(|| a.tokens.cmp(&b.tokens))
        });
        out.truncate(n_best);
        out
    }

    /// Adds probability mass `p_nb` to the prefix `prefix + tok`. A prefix the beam already holds
    /// keeps its stored context score; only a prefix new to the beam is scored.
    fn extend_map(
        next: &mut BTreeMap<Vec<u8>, Entry>,
        cur: &BTreeMap<Vec<u8>, Entry>,
        prefix: &[u8],
        tok: u8,
        p_nb: f32,
        ctx: f32,
        scorer: &dyn Scorer,
    ) {
        let mut key = Vec::with_capacity(prefix.len() + 1);
        key.extend_from_slice(prefix);
        key.push(tok);
        match next.get_mut(&key) {
            Some(n) => n.p_nb = lse(n.p_nb, p_nb),
            None => {
                let ctx = match cur.get(&key) {
                    Some(old) => old.ctx,
                    None => ctx + scorer.extend(prefix, tok),
                };
                next.insert(
                    key,
                    Entry {
                        p_b: NEG_INF,
                        p_nb,
                        ctx,
                    },
                );
            }
        }
    }

    #[test]
    fn the_places_of_a_text_are_those_of_its_best_path() {
        let row = |k: usize| {
            let mut r = vec![(0.1f32 / (VOCAB - 1) as f32).ln(); VOCAB];
            r[k] = 0.9f32.ln();
            r
        };
        let rows: Vec<f32> = [0, 5, 5, 0, 5, 7, 0].into_iter().flat_map(row).collect();
        // the same token twice needs a blank between them, another one does not
        assert_eq!(ctc_places(&rows, &[5, 5, 7]), [1, 4, 5]);
        // a token that no row shows stands where it costs least, in order
        let at = ctc_places(&rows, &[5, 9, 7]);
        assert!(at.len() == 3 && at.is_sorted_by(|a, b| a < b), "{at:?}");
        assert!(ctc_places(&rows, &[]).is_empty() && ctc_places(&[], &[5]).is_empty());
        // more tokens than rows
        assert!(ctc_places(&rows[..VOCAB], &[5, 7]).is_empty());
    }

    /// Bit for bit: the order in which the paths are summed must not change, for any beam, ties included.
    #[test]
    fn the_search_equals_the_one_with_ordered_maps() {
        struct Ctx;
        impl Scorer for Ctx {
            fn extend(&self, prefix: &[u8], next: u8) -> f32 {
                let last = prefix.last().copied().unwrap_or(0);
                -0.05 * ((u32::from(last) * 7 + u32::from(next)) % 11) as f32
                    + 0.01 * (prefix.len() % 3) as f32
            }
            fn finish(&self, prefix: &[u8]) -> f32 {
                0.1 * (prefix.len() % 4) as f32
            }
        }
        let bits = |h: Vec<Hypothesis>| -> Vec<(Vec<u8>, u32, u32)> {
            h.into_iter()
                .map(|h| (h.tokens, h.log_am.to_bits(), h.log_ctx.to_bits()))
                .collect()
        };
        let mut rng = Rng::from_seed(20261222);
        for case in 0..60 {
            let frames = 1 + case % 14;
            // few likely tokens (repeats and shared prefixes) or many; rounded values give ties
            let likely = if case % 2 == 0 { 4 } else { VOCAB };
            let mut lp = Vec::new();
            for _ in 0..frames {
                for c in 0..VOCAB {
                    let x: f64 = if c < likely { -6.0 * rng.f64() } else { -12.0 };
                    lp.push(match case % 5 {
                        0 => x.round() as f32,
                        1 if c == 3 => f32::NAN,
                        2 if c == 2 => NEG_INF,
                        _ => x as f32,
                    });
                }
            }
            for beam in [1, 2, 7, 16, 64] {
                for sc in [&NullScorer as &dyn Scorer, &Ctx] {
                    assert_eq!(
                        bits(beam_search(&lp, beam, beam, sc)),
                        bits(beam_search_maps(&lp, beam, beam, sc)),
                        "case {case}, beam {beam}"
                    );
                }
            }
        }
    }

    fn greedy(lp: &[f32]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut prev = usize::MAX;
        for r in lp.as_chunks::<VOCAB>().0 {
            let best = (0..VOCAB).fold(0, |b, i| if r[i] > r[b] { i } else { b });
            if best != prev && best != BLANK {
                out.push(best as u8);
            }
            prev = best;
        }
        out
    }

    #[test]
    fn the_length_scorer_adds_its_bonus_per_token_and_nothing_at_the_end() {
        let s = LengthScorer { per_token: 0.5 };
        assert_eq!(s.extend(&[], 1), 0.5);
        // a space is a token too
        assert_eq!(s.extend(&[1, 2], cw_core::token::SPACE), 0.5);
        assert_eq!(s.finish(&[1, 2, 3]), 0.0);
        // a zero bonus is neutral, as NullScorer is
        let z = LengthScorer { per_token: 0.0 };
        assert_eq!(z.extend(&[1], 2), NullScorer.extend(&[1], 2));
    }

    #[test]
    fn a_length_bonus_prefers_the_longer_hypothesis() {
        // one frame, blank 0.9, A 0.1: without a bonus the empty text wins (0.9 > 0.1)
        let lp = row(&[0.9, 0.1]);
        let plain = beam_search(&lp, 2, 2, &NullScorer);
        assert!(plain[0].tokens.is_empty());
        // a bonus of 3.0 for the token lifts "A" (ln 0.1 + 3 > ln 0.9)
        let long = beam_search(&lp, 2, 2, &LengthScorer { per_token: 3.0 });
        assert_eq!(long[0].tokens, vec![1]);
    }

    #[test]
    fn beam_beats_greedy_on_the_classic_example() {
        // blank 0.6, A 0.4 in both frames: greedy is empty, but P("A") = 0.64 > P("") = 0.36
        let lp: Vec<f32> = [row(&[0.6, 0.4]), row(&[0.6, 0.4])].concat();
        assert!(greedy(&lp).is_empty());
        let h = beam_search(&lp, 2, 2, &NullScorer);
        assert_eq!(h[0].tokens, vec![1]);
        assert!((h[0].log_am - 0.64f32.ln()).abs() < 1e-3, "{}", h[0].log_am);
        assert!(h[1].tokens.is_empty());
        assert!((h[1].log_am - 0.36f32.ln()).abs() < 1e-3);
        // a beam of 1 keeps only the locally better prefix but must not panic
        assert_eq!(beam_search(&lp, 1, 5, &NullScorer).len(), 1);
    }

    #[test]
    fn sharp_distributions_give_the_greedy_result() {
        let mut lp = Vec::new();
        for t in [0usize, 5, 5, 0, 7, 7, 7, 0, 0, 5, 3] {
            let mut p = [0.0001; 10];
            p[t] = 0.99;
            let s: f64 = p.iter().sum();
            let p: Vec<f64> = p.iter().map(|x| x / s).collect();
            lp.extend(row(&p));
        }
        let h = beam_search(&lp, 8, 1, &NullScorer);
        assert_eq!(h[0].tokens, greedy(&lp));
        assert_eq!(h[0].tokens, vec![5, 7, 5, 3]);
    }

    #[test]
    fn degenerate_inputs() {
        let h = beam_search(&[], 4, 3, &NullScorer);
        assert_eq!(h.len(), 1);
        assert!(h[0].tokens.is_empty() && h[0].log_am.abs() < 1e-9);
        // zero beam and zero n_best do not panic
        let lp = row(&[0.5, 0.5]);
        assert_eq!(beam_search(&lp, 0, 1, &NullScorer).len(), 1);
        assert!(beam_search(&lp, 3, 0, &NullScorer).is_empty());
        // a trailing partial row is ignored: same hypotheses, bit for bit
        let mut odd = lp.clone();
        odd.extend([0.0; 5]);
        let bits = |v: Vec<Hypothesis>| {
            v.into_iter()
                .map(|h| (h.tokens, h.log_am.to_bits()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            bits(beam_search(&odd, 3, 3, &NullScorer)),
            bits(beam_search(&lp, 3, 3, &NullScorer))
        );
        // beam = 1 follows the single best prefix per frame
        let two: Vec<f32> = [row(&[0.6, 0.4]), row(&[0.6, 0.4])].concat();
        assert!(beam_search(&two, 1, 5, &NullScorer)[0].tokens.is_empty());
        // +infinity is not a log-probability: impossible, never ranks first
        let mut inf = row(&[0.5, 0.5]);
        inf[1] = f32::INFINITY;
        let h = beam_search(&inf, 3, 3, &NullScorer);
        assert!(h
            .iter()
            .all(|x| x.log_am.is_finite() && x.tokens.is_empty()));
        // NaN counts as impossible
        let mut nan = row(&[0.5, 0.5]);
        nan[1] = f32::NAN;
        let h = beam_search(&nan, 3, 3, &NullScorer);
        assert!(h
            .iter()
            .all(|x| x.log_am.is_finite() && x.tokens.is_empty()));
    }

    #[test]
    fn results_are_sorted_and_unique() {
        let mut rng = Rng::from_seed(11);
        let mut lp = Vec::new();
        for _ in 0..12 {
            let p: Vec<f64> = (0..4).map(|_| rng.range(0.05, 1.0)).collect();
            let s: f64 = p.iter().sum();
            lp.extend(row(&p.iter().map(|x| x / s).collect::<Vec<_>>()));
        }
        let h = beam_search(&lp, 16, 10, &NullScorer);
        assert!(h.len() > 3);
        for w in h.windows(2) {
            assert!(w[0].score() >= w[1].score());
        }
        let mut seen = std::collections::BTreeSet::new();
        assert!(h.iter().all(|x| seen.insert(x.tokens.clone())));
    }

    #[test]
    fn forward_score_matches_the_brute_force_sum() {
        let mut rng = Rng::from_seed(21);
        for _ in 0..30 {
            let rows: Vec<Vec<f64>> = (0..5)
                .map(|_| {
                    let p: Vec<f64> = (0..3).map(|_| rng.range(0.05, 1.0)).collect();
                    let s: f64 = p.iter().sum();
                    p.iter().map(|x| x / s).collect()
                })
                .collect();
            let lp: Vec<f32> = rows.iter().flat_map(|r| row(r)).collect();
            for (tokens, want) in brute_force(&rows) {
                let got = ctc_log_prob(&lp, &tokens);
                assert!(
                    (f64::from(got) - want.ln()).abs() < 1e-4,
                    "{tokens:?}: {got} vs {}",
                    want.ln()
                );
            }
        }
    }

    #[test]
    fn forward_score_edge_cases() {
        // no frames: only the empty sequence is possible
        assert_eq!(ctc_log_prob(&[], &[]), 0.0);
        assert_eq!(ctc_log_prob(&[], &[1]), f32::NEG_INFINITY);
        // a doubled token needs a blank between: impossible in 2 frames, fine in 3
        let r = row(&[0.2, 0.8]);
        let two: Vec<f32> = [r.clone(), r.clone()].concat();
        let three: Vec<f32> = [r.clone(), r.clone(), r.clone()].concat();
        assert_eq!(ctc_log_prob(&two, &[1, 1]), f32::NEG_INFINITY);
        assert!(ctc_log_prob(&three, &[1, 1]).is_finite());
        // the best beam hypothesis scores exactly what the forward algorithm says
        let h = beam_search(&three, 100, 1, &NullScorer);
        assert!((h[0].log_am - ctc_log_prob(&three, &h[0].tokens)).abs() < 1e-4);
        // NaN is impossible, not a crash
        let mut nan = r.clone();
        nan[1] = f32::NAN;
        assert_eq!(ctc_log_prob(&nan, &[1]), f32::NEG_INFINITY);
    }

    #[test]
    fn the_result_is_deterministic() {
        let mut rng = Rng::from_seed(5);
        let mut lp = Vec::new();
        for _ in 0..30 {
            let p: Vec<f64> = (0..5).map(|_| rng.range(0.01, 1.0)).collect();
            let s: f64 = p.iter().sum();
            lp.extend(row(&p.iter().map(|x| x / s).collect::<Vec<_>>()));
        }
        let a = beam_search(&lp, 10, 5, &NullScorer);
        let b = beam_search(&lp, 10, 5, &NullScorer);
        assert_eq!(
            a.iter()
                .map(|h| (h.tokens.clone(), h.log_am.to_bits()))
                .collect::<Vec<_>>(),
            b.iter()
                .map(|h| (h.tokens.clone(), h.log_am.to_bits()))
                .collect::<Vec<_>>()
        );
    }

    struct Penalty(u8);

    impl Scorer for Penalty {
        fn extend(&self, _prefix: &[u8], next: u8) -> f32 {
            if next == self.0 {
                -100.0
            } else {
                0.0
            }
        }

        fn finish(&self, _prefix: &[u8]) -> f32 {
            0.0
        }
    }

    #[test]
    fn a_scorer_can_remove_a_token_from_the_best_hypothesis() {
        // B (token 2) is the most likely token in both frames
        let lp: Vec<f32> = [row(&[0.1, 0.2, 0.7]), row(&[0.1, 0.2, 0.7])].concat();
        let plain = beam_search(&lp, 10, 1, &NullScorer);
        assert_eq!(plain[0].tokens, vec![2]);
        let h = beam_search(&lp, 10, 3, &Penalty(2));
        // without B the best answer is A (token 1): 0.2*0.2 + 0.2*0.1 + 0.1*0.2 = 0.08
        assert_eq!(h[0].tokens, vec![1]);
        assert!((h[0].log_am - 0.08f32.ln()).abs() < 1e-3, "{}", h[0].log_am);
        assert!(h[0].log_ctx.abs() < 1e-6);
        // B is still there, but carries the penalty and ranks far below
        let b = h.iter().find(|x| x.tokens.contains(&2)).unwrap();
        let n_b = b.tokens.iter().filter(|&&t| t == 2).count() as f32;
        assert!((b.log_ctx + 100.0 * n_b).abs() < 1e-3);
        assert!(b.score() < h[0].score() - 90.0);
    }

    /// Records what the scorer was asked.
    struct Spy {
        calls: Mutex<Vec<(Vec<u8>, u8)>>,
        finished: Mutex<Vec<Vec<u8>>>,
    }

    impl Scorer for Spy {
        fn extend(&self, prefix: &[u8], next: u8) -> f32 {
            self.calls.lock().unwrap().push((prefix.to_vec(), next));
            -0.5
        }

        fn finish(&self, prefix: &[u8]) -> f32 {
            self.finished.lock().unwrap().push(prefix.to_vec());
            -1.0
        }
    }

    #[test]
    fn context_score_is_summed_per_token_once_and_finish_is_added_at_the_end() {
        let spy = Spy {
            calls: Mutex::new(Vec::new()),
            finished: Mutex::new(Vec::new()),
        };
        // one certain token in each of two frames separated by blanks: the hypothesis [1, 2]
        let lp: Vec<f32> = [
            row(&[0.0001, 0.9999]),
            row(&[0.9999, 0.0001, 0.0001]),
            row(&[0.0001, 0.0001, 0.9998]),
        ]
        .concat();
        let h = beam_search(&lp, 5, 1, &spy);
        assert_eq!(h[0].tokens, vec![1, 2]);
        assert!(
            (h[0].log_ctx - (-0.5 - 0.5 - 1.0)).abs() < 1e-6,
            "{}",
            h[0].log_ctx
        );
        let calls = spy.calls.lock().unwrap();
        // every (prefix, token) pair is scored once even though several frames reach it
        let mut sorted = calls.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), calls.len(), "{calls:?}");
        assert!(calls.contains(&(vec![1], 2)));
        assert!(spy
            .finished
            .lock()
            .unwrap()
            .iter()
            .any(|p| p == &vec![1u8, 2]));
    }

    #[test]
    fn a_prefix_the_beam_already_holds_is_not_scored_again() {
        // all tokens stay likely in every frame, so the same prefixes are reached again and again
        let spy = Spy {
            calls: Mutex::new(Vec::new()),
            finished: Mutex::new(Vec::new()),
        };
        let lp: Vec<f32> = (0..6).flat_map(|_| row(&[0.4, 0.3, 0.3])).collect();
        // 3 tokens, 6 frames: at most 1093 prefixes, so nothing is pruned and re-created
        let h = beam_search(&lp, 2000, 5, &spy);
        let calls = spy.calls.lock().unwrap();
        let mut distinct = calls.clone();
        distinct.sort();
        distinct.dedup();
        assert!(
            calls.len() > 20,
            "the test must exercise many extensions: {}",
            calls.len()
        );
        assert_eq!(
            distinct.len(),
            calls.len(),
            "a (prefix, token) pair was scored twice"
        );
        // the stored score of a prefix stays the sum over its tokens, plus finish
        for x in &h {
            assert!(
                (x.log_ctx - (-0.5 * x.tokens.len() as f32 - 1.0)).abs() < 1e-5,
                "{x:?}"
            );
        }
    }

    /// Exact probability of every collapsed output over all paths.
    fn brute_force(rows: &[Vec<f64>]) -> Vec<(Vec<u8>, f64)> {
        let n = rows[0].len();
        let t = rows.len();
        let mut map: BTreeMap<Vec<u8>, f64> = BTreeMap::new();
        for code in 0..n.pow(t as u32) {
            let (mut c, mut p) = (code, 1.0f64);
            let mut path = Vec::new();
            for r in rows {
                path.push(c % n);
                p *= r[c % n];
                c /= n;
            }
            let mut out = Vec::new();
            let mut prev = usize::MAX;
            for &x in &path {
                if x != prev && x != 0 {
                    out.push(x as u8);
                }
                prev = x;
            }
            *map.entry(out).or_insert(0.0) += p;
        }
        let mut v: Vec<_> = map.into_iter().collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v
    }

    #[test]
    fn matches_full_summation_over_all_paths() {
        let mut rng = Rng::from_seed(99);
        for _ in 0..40 {
            let rows: Vec<Vec<f64>> = (0..4)
                .map(|_| {
                    let p: Vec<f64> = (0..3).map(|_| rng.range(0.02, 1.0)).collect();
                    let s: f64 = p.iter().sum();
                    p.iter().map(|x| x / s).collect()
                })
                .collect();
            let lp: Vec<f32> = rows.iter().flat_map(|r| row(r)).collect();
            let want = brute_force(&rows);
            let got = beam_search(&lp, 1000, 5, &NullScorer);
            assert_eq!(got[0].tokens, want[0].0, "{rows:?}");
            assert!((f64::from(got[0].log_am) - want[0].1.ln()).abs() < 1e-4);
            // the whole ranking agrees, not only the best
            for (g, w) in got.iter().zip(&want) {
                assert_eq!(g.tokens, w.0);
                assert!((f64::from(g.log_am) - w.1.ln()).abs() < 1e-4);
            }
        }
    }
}
