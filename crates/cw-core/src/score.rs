//! Quality measures (SPEC §11).

use crate::decoder::DecodedChar;
use crate::rng::Rng;
use crate::token::{decode, encode_lossy, token_str, SPACE};

/// SPEC §11 normalisation: encode_lossy + collapse/trim spaces.
pub fn normalize_for_scoring(text: &str) -> Vec<u8> {
    encode_lossy(text)
}

/// Levenshtein distance over tokens (insert/delete/substitute cost 1).
pub fn edit_distance(a: &[u8], b: &[u8]) -> usize {
    edit_distance_by(a, b, |x, y| x == y)
}

/// Levenshtein distance of two sequences (insert, delete and substitute cost 1) in which `same(x, y)` says whether an
/// element `x` of `a` matches an element `y` of `b`. The one edit distance of the workspace (T34.19): tokens
/// ([`edit_distance`]), characters, and the reports' rules for `?` (it matches anything on both sides in `cw-lab`'s
/// disagreement report, only in the second text in the recording report) are all a choice of `same`. A bounded
/// distance without allocation for a hot loop is `cw_lang::callposterior` (on purpose a separate function).
pub fn edit_distance_by<T>(a: &[T], b: &[T], same: impl Fn(&T, &T) -> bool) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, x) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(!same(x, y));
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Accumulates micro-averaged CER over many (reference, hypothesis) pairs.
#[derive(Default, Clone, Debug)]
pub struct CerAccum {
    /// Total edit distance.
    pub errors: u64,
    /// Total reference length in tokens.
    pub ref_len: u64,
}

impl CerAccum {
    /// Add one (reference, hypothesis) pair; both are normalised first.
    pub fn add(&mut self, reference: &str, hypothesis: &str) {
        let r = normalize_for_scoring(reference);
        let h = normalize_for_scoring(hypothesis);
        self.errors += edit_distance(&r, &h) as u64;
        self.ref_len += r.len() as u64;
    }

    /// Like [`CerAccum::add`], but spaces are ignored on both sides: the denominator is the number
    /// of reference tokens that are not spaces. Word-gap errors (a lost or inserted space) do not
    /// count; it separates "wrong letters" from "wrong word boundaries".
    pub fn add_no_space(&mut self, reference: &str, hypothesis: &str) {
        let strip = |v: Vec<u8>| -> Vec<u8> { v.into_iter().filter(|&t| t != SPACE).collect() };
        let r = strip(normalize_for_scoring(reference));
        let h = strip(normalize_for_scoring(hypothesis));
        self.errors += edit_distance(&r, &h) as u64;
        self.ref_len += r.len() as u64;
    }

    /// `errors / max(1, ref_len)`.
    pub fn cer(&self) -> f64 {
        self.errors as f64 / self.ref_len.max(1) as f64
    }

    /// Add the counts of another accumulator.
    pub fn merge(&mut self, other: &CerAccum) {
        self.errors += other.errors;
        self.ref_len += other.ref_len;
    }
}

/// Fraction of `callsigns` present in `hypothesis` as whole space-separated words.
/// Returns (found, total).
pub fn callsign_hits(callsigns: &[String], hypothesis: &str) -> (usize, usize) {
    let hyp = decode(&normalize_for_scoring(hypothesis));
    let words: Vec<&str> = hyp.split(' ').collect();
    let found = callsigns
        .iter()
        .filter(|c| {
            let c = decode(&normalize_for_scoring(c));
            words.iter().any(|w| *w == c)
        })
        .count();
    (found, callsigns.len())
}

/// Per-reference-position error counts from a minimal edit alignment of `reference` to
/// `hypothesis`: a substitution or a deletion counts at the reference token it concerns, an
/// insertion at the following reference token (the last one when it comes at the end). The sum
/// equals [`edit_distance`] when `reference` is not empty; for an empty reference the result is
/// empty. Used to turn errors into a rate over time (a stream of known token times).
pub fn edit_ref_errors(reference: &[u8], hypothesis: &[u8]) -> Vec<u8> {
    let (n, m) = (reference.len(), hypothesis.len());
    let w = m + 1;
    let mut d = vec![0u32; (n + 1) * w];
    for (j, cell) in d.iter_mut().enumerate().take(m + 1) {
        *cell = j as u32;
    }
    for i in 1..=n {
        d[i * w] = i as u32;
        for j in 1..=m {
            let sub = d[(i - 1) * w + j - 1] + u32::from(reference[i - 1] != hypothesis[j - 1]);
            d[i * w + j] = sub.min(d[(i - 1) * w + j] + 1).min(d[i * w + j - 1] + 1);
        }
    }
    let mut out = vec![0u8; n];
    if n == 0 {
        return out;
    }
    let (mut i, mut j) = (n, m);
    let bump = |out: &mut Vec<u8>, k: usize| out[k] = out[k].saturating_add(1);
    while i > 0 || j > 0 {
        if i > 0 && j > 0 {
            let same = reference[i - 1] == hypothesis[j - 1];
            if d[i * w + j] == d[(i - 1) * w + j - 1] + u32::from(!same) {
                if !same {
                    bump(&mut out, i - 1);
                }
                i -= 1;
                j -= 1;
                continue;
            }
        }
        if i > 0 && d[i * w + j] == d[(i - 1) * w + j] + 1 {
            bump(&mut out, i - 1); // reference token missing in the hypothesis
            i -= 1;
        } else {
            bump(&mut out, i.min(n - 1)); // extra hypothesis token: charged to the next reference token
            j -= 1;
        }
    }
    out
}

/// The shape every callsign has (T34.20): 3-14 characters of `A-Z`, `0-9` and `/`, with at least one letter and one digit.
/// The two checks built on it add their own exclusion, on purpose different: [`callsign_shaped`] (words of a decoded text)
/// leaves out a report word, `cw_lang::profile::valid_call` (a callsign the operator typed) a `/` at the start or the end.
pub fn has_callsign_form(w: &str) -> bool {
    let n = w.chars().count();
    (3..=14).contains(&n)
        && w.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '/')
        && w.chars().any(|c| c.is_ascii_uppercase())
        && w.chars().any(|c| c.is_ascii_digit())
}

/// Whether `w` has the shape of a callsign: [`has_callsign_form`] and not a report word (`5NN`, `9NN`, `ENN`).
pub fn callsign_shaped(w: &str) -> bool {
    has_callsign_form(w) && !matches!(w, "5NN" | "9NN" | "ENN")
}

/// Raw precision of callsigns in a hypothesis, at 100% coverage: of the words of `hypothesis`
/// that have the shape of a callsign, how many are whole words of `reference`. Returns
/// (correct, total). It does not use the confidence of the decoder; a precision-versus-coverage
/// curve needs calibration (T8.4, T11.6).
pub fn callsign_precision(reference: &str, hypothesis: &str) -> (usize, usize) {
    let r = decode(&normalize_for_scoring(reference));
    let h = decode(&normalize_for_scoring(hypothesis));
    let ref_words: Vec<&str> = r.split(' ').collect();
    let mut correct = 0;
    let mut total = 0;
    for w in h.split(' ').filter(|w| callsign_shaped(w)) {
        total += 1;
        if ref_words.contains(&w) {
            correct += 1;
        }
    }
    (correct, total)
}

/// Words of a decoded character stream with the stream time of their first character and the
/// lowest confidence of their characters (words are split at space tokens).
pub fn timed_words(chars: &[DecodedChar]) -> Vec<TimedWord> {
    let mut out: Vec<TimedWord> = Vec::new();
    let mut cur: Option<TimedWord> = None;
    for c in chars {
        if c.token == SPACE {
            out.extend(cur.take());
            continue;
        }
        let Some(s) = token_str(c.token) else {
            continue;
        };
        match &mut cur {
            Some(w) => {
                w.text.push_str(s);
                w.min_conf = w.min_conf.min(c.confidence);
            }
            None => {
                cur = Some(TimedWord {
                    text: s.to_string(),
                    time_s: c.time_s,
                    min_conf: c.confidence,
                })
            }
        }
    }
    out.extend(cur);
    out
}

/// A decoded word (see [`timed_words`]).
#[derive(Clone, Debug, PartialEq)]
pub struct TimedWord {
    /// The word's text.
    pub text: String,
    /// Stream time of its first character.
    pub time_s: f64,
    /// The lowest confidence of its characters.
    pub min_conf: f32,
}

/// Callsign candidates of a decoded stream for the precision-versus-coverage measure (T11.6):
/// every word with the shape of a callsign (as in [`callsign_precision`]), with its confidence
/// (the lowest of its characters) and whether it is a whole word of `reference`.
pub fn callsign_candidates(reference: &str, chars: &[DecodedChar]) -> Vec<(f32, bool)> {
    let r = decode(&normalize_for_scoring(reference));
    let ref_words: Vec<&str> = r.split(' ').collect();
    timed_words(chars)
        .into_iter()
        .filter(|w| callsign_shaped(&w.text))
        .map(|w| (w.min_conf, ref_words.contains(&w.text.as_str())))
        .collect()
}

/// Precision at a coverage: of the `ceil(coverage · N)` most confident candidates (ties keep
/// their order), how many are correct. Returns (correct, taken); `(0, 0)` without candidates.
/// At coverage 1 it equals the raw precision. It depends only on the order of confidences, so
/// it needs no calibration.
pub fn precision_at_coverage(candidates: &[(f32, bool)], coverage: f64) -> (usize, usize) {
    let n = candidates.len();
    if n == 0 {
        return (0, 0);
    }
    let take = ((coverage.clamp(0.0, 1.0) * n as f64).ceil() as usize).clamp(1, n);
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| candidates[b].0.total_cmp(&candidates[a].0)); // stable
    let correct = order[..take].iter().filter(|&&i| candidates[i].1).count();
    (correct, take)
}

/// One QSO of a contest log, for the QSO-level measure (T11.6).
#[derive(Clone, Debug, PartialEq)]
pub struct LoggedQso {
    /// The other station's callsign.
    pub call: String,
    /// The exchange fields it sent (e.g. `["5NN", "15"]`).
    pub exchange: Vec<String>,
    /// Stream time of the start of the QSO.
    pub t_start_s: f64,
    /// Stream time of its end.
    pub t_end_s: f64,
}

/// QSO level: how many logged QSOs the decoder got, i.e. whose callsign and every exchange
/// field appear as whole words of the decoded stream with a time inside
/// `[t_start_s − margin_s, t_end_s + margin_s]` (a field repeated in the exchange must appear
/// that many times). Returns (got, total).
pub fn qso_hits(log: &[LoggedQso], words: &[TimedWord], margin_s: f64) -> (usize, usize) {
    let norm = |s: &str| decode(&normalize_for_scoring(s));
    let got = log
        .iter()
        .filter(|q| {
            let mut inside: Vec<&str> = words
                .iter()
                .filter(|w| w.time_s >= q.t_start_s - margin_s && w.time_s <= q.t_end_s + margin_s)
                .map(|w| w.text.as_str())
                .collect();
            let mut need: Vec<String> = vec![norm(&q.call)];
            need.extend(q.exchange.iter().map(|f| norm(f)));
            need.iter()
                .all(|f| match inside.iter().position(|w| w == f) {
                    Some(i) => {
                        inside.swap_remove(i);
                        true
                    }
                    None => false,
                })
        })
        .count();
    (got, log.len())
}

/// Percentile bootstrap interval (95%) of the ratio `sum(num) / sum(den)` over clips: each of
/// `reps` replicates resamples the clips with replacement. Returns (low, high); `(0.0, 0.0)` when
/// there are no clips or the denominators sum to zero. With few clips that have errors the
/// interval is unreliable (at zero errors it collapses to a point): report counts beside it.
/// `num` and `den` must have the same length (extra elements of the longer one are ignored).
pub fn bootstrap_ratio_ci(num: &[u64], den: &[u64], reps: u32, rng: &mut Rng) -> (f64, f64) {
    let n = num.len().min(den.len());
    if n == 0 || reps == 0 || den[..n].iter().sum::<u64>() == 0 {
        return (0.0, 0.0);
    }
    let mut ratios = Vec::with_capacity(reps as usize);
    for _ in 0..reps {
        let (mut a, mut b) = (0u64, 0u64);
        for _ in 0..n {
            let k = rng.int_range(0, n as i64) as usize;
            a += num[k];
            b += den[k];
        }
        ratios.push(if b == 0 { 0.0 } else { a as f64 / b as f64 });
    }
    ratios.sort_by(|x, y| x.total_cmp(y));
    let r = ratios.len();
    let lo = ((0.025 * r as f64).floor() as usize).min(r - 1);
    let hi = (((0.975 * r as f64).ceil() as usize).max(1) - 1).min(r - 1);
    (ratios[lo], ratios[hi])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::token::encode;

    fn ed(a: &str, b: &str) -> usize {
        edit_distance(&encode(a).unwrap(), &encode(b).unwrap())
    }

    #[test]
    fn callsign_form_and_its_two_variants_on_the_edge_cases() {
        // (word, has_callsign_form, callsign_shaped, valid_call as cw-lang defines it: form and no `/` at an end)
        let valid_call = |w: &str| has_callsign_form(w) && !w.starts_with('/') && !w.ends_with('/');
        for (w, form, shaped, valid) in [
            ("SP9XYZ", true, true, true),
            ("K1A", true, true, true),
            ("5NN", true, false, true),
            ("9NN", true, false, true),
            ("ENN", false, false, false),
            ("DL/SP9XYZ", true, true, true),
            ("SP9XYZ/P", true, true, true),
            ("/SP9XYZ", true, true, false),
            ("SP9XYZ/", true, true, false),
            ("K1", false, false, false),
            ("ABCDEFGHIJKLM1", true, true, true),
            ("ABCDEFGHIJKLMN1", false, false, false),
            ("sp9xyz", false, false, false),
            ("SP9X?Z", false, false, false),
            ("CQTEST", false, false, false),
            ("599", false, false, false),
            ("ŁA1A", false, false, false),
            ("", false, false, false),
        ] {
            assert_eq!(has_callsign_form(w), form, "{w}");
            assert_eq!(callsign_shaped(w), shaped, "{w}");
            assert_eq!(valid_call(w), valid, "{w}");
        }
    }

    #[test]
    fn edit_distance_by_takes_the_rule_of_what_matches() {
        let c = |t: &str| t.chars().collect::<Vec<char>>();
        let eq = |x: &char, y: &char| x == y;
        assert_eq!(edit_distance_by(&c("ŁÓDŹ"), &c("LODZ"), eq), 3);
        assert_eq!(edit_distance_by(&c("ŁÓDŹ"), &c("ŁÓDŹ"), eq), 0);
        assert_eq!(edit_distance_by(&c(""), &c("ABC"), eq), 3);
        assert_eq!(edit_distance_by(&c("ABC"), &c(""), eq), 3);
        // `?` only in the second text (the recording report)
        let wild_b = |x: &char, y: &char| x == y || *y == '?';
        assert_eq!(edit_distance_by(&c("SV9RN"), &c("S?9RN"), wild_b), 0);
        assert_eq!(edit_distance_by(&c("S?9RN"), &c("SV9RN"), wild_b), 1);
        // `?` on both sides (the disagreement report), over bytes
        let wild = |x: &u8, y: &u8| x == y || *x == b'?' || *y == b'?';
        assert_eq!(edit_distance_by(b"S?9RN", b"SV9RN", wild), 0);
        assert_eq!(edit_distance_by(b"SV9RN", b"S?9RN", wild), 0);
        assert_eq!(edit_distance_by(b"S?ERN", b"SV9RN", wild), 1);
        // tokens: the same as `edit_distance`
        assert_eq!(
            edit_distance_by(b"KITTEN", b"SITTING", |x, y| x == y),
            edit_distance(b"KITTEN", b"SITTING")
        );
    }

    #[test]
    fn edit_distances() {
        assert_eq!(ed("", ""), 0);
        assert_eq!(ed("ABC", ""), 3);
        assert_eq!(ed("", "AB"), 2);
        assert_eq!(ed("KITTEN", "SITTING"), 3);
        assert_eq!(ed("CQ DE", "CQDE"), 1);
        assert_eq!(ed("ABC", "ABC"), 0);
    }

    #[test]
    fn prosign_is_one_token() {
        let mut c = CerAccum::default();
        c.add("<SK>", "");
        assert_eq!((c.errors, c.ref_len), (1, 1));
    }

    #[test]
    fn cer_accumulation() {
        let mut c = CerAccum::default();
        c.add("ABCD", "ABXD");
        c.add("AB", "AB");
        assert!((c.cer() - 1.0 / 6.0).abs() < 1e-12);
        let mut d = CerAccum::default();
        d.add("", "ABC");
        assert_eq!((d.errors, d.ref_len), (3, 0));
        assert!((d.cer() - 3.0).abs() < 1e-12);
        c.merge(&d);
        assert_eq!((c.errors, c.ref_len), (4, 6));
    }

    #[test]
    fn normalization() {
        assert_eq!(
            normalize_for_scoring("  cq   test#  "),
            encode("CQ TEST").unwrap()
        );
    }

    #[test]
    fn callsigns() {
        let c = vec!["SP9ABC".to_string()];
        assert_eq!(callsign_hits(&c, "CQ SP9ABC TEST"), (1, 1));
        assert_eq!(callsign_hits(&c, "CQ SP9ABCD"), (0, 1));
        assert_eq!(callsign_hits(&[], "X"), (0, 0));
    }
    #[test]
    fn cer_no_space_values() {
        let mut c = CerAccum::default();
        c.add_no_space("CQ DE", "CQDE");
        assert_eq!((c.errors, c.ref_len), (0, 4));
        let mut p = CerAccum::default();
        p.add("CQ DE", "CQDE");
        assert_eq!((p.errors, p.ref_len), (1, 5));
        let mut d = CerAccum::default();
        d.add_no_space("AB CD", "A BCD");
        assert_eq!((d.errors, d.ref_len), (0, 4));
        let mut e = CerAccum::default();
        e.add_no_space("ABCD", "ABXD");
        assert_eq!((e.errors, e.ref_len), (1, 4));
    }

    #[test]
    fn callsign_precision_values() {
        // one wrong and one right callsign-shaped word; `5NN` and plain words are not counted
        assert_eq!(
            callsign_precision("CQ SP9ABC TEST", "CQ SP9ABD SP9ABC TEST"),
            (1, 2)
        );
        assert_eq!(callsign_precision("CQ SP9ABC", "CQ TEST 5NN"), (0, 0));
        assert_eq!(callsign_precision("CQ SP9ABC", ""), (0, 0));
        assert_eq!(
            callsign_precision("SP9ABC DE K1ABC", "SP9ABC DE K1ABC"),
            (2, 2)
        );
        assert_eq!(callsign_precision("CQ SP9ABC", "CQ SP9ABCD"), (0, 1));
    }

    #[test]
    fn edit_ref_errors_values() {
        let e = |a: &str, b: &str| edit_ref_errors(&encode(a).unwrap(), &encode(b).unwrap());
        assert_eq!(e("ABCD", "ABXD"), vec![0, 0, 1, 0]);
        assert_eq!(e("ABC", "AC"), vec![0, 1, 0]);
        assert_eq!(e("AC", "ABC"), vec![0, 1]);
        assert_eq!(e("ABC", "ABC"), vec![0, 0, 0]);
        assert_eq!(e("AB", "ABX"), vec![0, 1]); // trailing insertion lands on the last token
        assert_eq!(e("", "AB"), Vec::<u8>::new());
        assert_eq!(e("AB", ""), vec![1, 1]);
    }

    #[test]
    fn edit_ref_errors_sum_equals_distance_for_random_pairs() {
        for seed in 0..200u64 {
            let mut rng = Rng::from_seed(seed);
            let la = rng.int_range(1, 20) as usize;
            let lb = rng.int_range(0, 20) as usize;
            let a: Vec<u8> = (0..la).map(|_| rng.int_range(2, 6) as u8).collect();
            let b: Vec<u8> = (0..lb).map(|_| rng.int_range(2, 6) as u8).collect();
            let sum: usize = edit_ref_errors(&a, &b).iter().map(|&x| x as usize).sum();
            assert_eq!(sum, edit_distance(&a, &b), "seed {seed}");
        }
    }

    #[test]
    fn bootstrap_known_cases() {
        let mut rng = Rng::from_seed(1);
        // every clip has the same ratio: the interval is that ratio
        let num = vec![1u64; 50];
        let den = vec![10u64; 50];
        let (lo, hi) = bootstrap_ratio_ci(&num, &den, 500, &mut rng);
        assert!((lo - 0.1).abs() < 1e-12 && (hi - 0.1).abs() < 1e-12);
        // no errors: collapses to zero
        assert_eq!(
            bootstrap_ratio_ci(&vec![0; 50], &den, 500, &mut rng),
            (0.0, 0.0)
        );
        // empty input and zero denominators
        assert_eq!(bootstrap_ratio_ci(&[], &[], 500, &mut rng), (0.0, 0.0));
        assert_eq!(
            bootstrap_ratio_ci(&[1, 2], &[0, 0], 500, &mut rng),
            (0.0, 0.0)
        );
        // half of the clips at 0, half at 1: ratio 0.5, binomial interval about 0.5 +- 0.14
        let mut num = vec![0u64; 25];
        num.extend(vec![10u64; 25]);
        let (lo, hi) = bootstrap_ratio_ci(&num, &den, 2000, &mut rng);
        assert!((lo - 0.36).abs() < 0.03, "lo {lo}");
        assert!((hi - 0.64).abs() < 0.03, "hi {hi}");
        assert!(lo <= 0.5 && 0.5 <= hi);
    }

    #[test]
    fn bootstrap_is_deterministic() {
        let num: Vec<u64> = (0..40).map(|i| i % 7).collect();
        let den = vec![10u64; 40];
        let a = bootstrap_ratio_ci(&num, &den, 1000, &mut Rng::from_seed(9));
        let b = bootstrap_ratio_ci(&num, &den, 1000, &mut Rng::from_seed(9));
        assert_eq!(a.0.to_bits(), b.0.to_bits());
        assert_eq!(a.1.to_bits(), b.1.to_bits());
    }
    fn chars(spec: &[(&str, f64, f32)]) -> Vec<DecodedChar> {
        // each entry is one word: its text, start time and the confidence of every character
        let mut out = Vec::new();
        for (k, (w, t, c)) in spec.iter().enumerate() {
            if k > 0 {
                out.push(DecodedChar::new(SPACE, *t - 0.05, 1.0));
            }
            for (i, tok) in encode(w).unwrap().into_iter().enumerate() {
                out.push(DecodedChar::new(tok, t + 0.1 * i as f64, *c));
            }
        }
        out
    }

    #[test]
    fn timed_words_take_the_first_time_and_the_lowest_confidence() {
        let mut c = chars(&[("CQ", 1.0, 0.9), ("SP9ABC", 2.0, 0.8)]);
        c[4].confidence = 0.2; // the "9"
        let w = timed_words(&c);
        assert_eq!(w.len(), 2);
        assert_eq!(w[1].text, "SP9ABC");
        assert!((w[1].time_s - 2.0).abs() < 1e-9);
        assert!((w[1].min_conf - 0.2).abs() < 1e-6);
        assert!(timed_words(&[]).is_empty());
    }

    #[test]
    fn precision_at_coverage_ranks_by_confidence() {
        // reference has SP9ABC and DL1XYZ; the decoder also wrote OK1AB (wrong) and G4XX (wrong)
        let c = chars(&[
            ("SP9ABC", 0.0, 0.95),
            ("OK1AB", 1.0, 0.40),
            ("5NN", 2.0, 0.99),
            ("DL1XYZ", 3.0, 0.90),
            ("G4XX", 4.0, 0.70),
        ]);
        let cand = callsign_candidates("CQ SP9ABC DL1XYZ 5NN", &c);
        assert_eq!(cand.len(), 4, "5NN is not a callsign");
        // order: SP9ABC .95 ok, DL1XYZ .90 ok, G4XX .70 bad, OK1AB .40 bad
        assert_eq!(precision_at_coverage(&cand, 0.5), (2, 2));
        assert_eq!(precision_at_coverage(&cand, 0.75), (2, 3));
        assert_eq!(precision_at_coverage(&cand, 0.8), (2, 4), "ceil(3.2) = 4");
        assert_eq!(precision_at_coverage(&cand, 1.0), (2, 4));
        assert_eq!(precision_at_coverage(&cand, 0.0), (1, 1), "at least one");
        assert_eq!(precision_at_coverage(&[], 0.5), (0, 0));
        // coverage 1 is the raw precision
        let hyp = "SP9ABC OK1AB 5NN DL1XYZ G4XX";
        assert_eq!(
            callsign_precision("CQ SP9ABC DL1XYZ 5NN", hyp),
            precision_at_coverage(&cand, 1.0)
        );
        // ties keep the time order
        let tie = [(0.5, false), (0.5, true)];
        assert_eq!(precision_at_coverage(&tie, 0.5), (0, 1));
    }

    #[test]
    fn qso_hits_need_call_and_exchange_inside_the_window() {
        let words = timed_words(&chars(&[
            ("SP9ABC", 10.0, 1.0),
            ("5NN", 11.0, 1.0),
            ("15", 12.0, 1.0),
            ("DL1XYZ", 30.0, 1.0),
            ("5NN", 31.0, 1.0),
            ("14", 50.0, 1.0),
        ]));
        let q = |call: &str, ex: &[&str], t0: f64, t1: f64| LoggedQso {
            call: call.into(),
            exchange: ex.iter().map(|s| s.to_string()).collect(),
            t_start_s: t0,
            t_end_s: t1,
        };
        let log = vec![
            q("SP9ABC", &["5NN", "15"], 10.0, 12.5), // all inside
            q("DL1XYZ", &["5NN", "14"], 30.0, 32.0), // "14" only at 50 s
            q("dl1xyz", &["5NN"], 30.0, 32.0),       // case does not matter
            q("OK1AB", &[], 0.0, 100.0),             // never decoded
            q("SP9ABC", &["5NN", "5NN"], 9.0, 13.0), // 5NN needed twice, there once
        ];
        assert_eq!(qso_hits(&log, &words, 2.0), (2, 5));
        // a wide margin brings the "14" in
        assert_eq!(qso_hits(&log[1..2], &words, 20.0), (1, 1));
        assert_eq!(qso_hits(&[], &words, 1.0), (0, 0));
    }
}
