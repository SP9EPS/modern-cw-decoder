//! A callsign as a posterior over a finite list of hypotheses, summed over the repetitions (T21.7).
//!
//! The words of a transmission that have the shape of a callsign are the *readings*; each has a
//! segment of the log-probability rows of the acoustic model. Readings that look like repeats of
//! one callsign form a group. For a group the candidate set `C` is the readings, the variants of
//! the beam search, the book callsigns within two edits of them and the callsigns heard earlier.
//! Every candidate is scored on every segment of the group with the exact CTC forward sum
//! ([`ctc_log_prob`]): `S(c) = Σ_r s_r(c) + ln π(c)`, `p(c) = softmax_C(S)`. The prior `π` is 0 for
//! a book callsign and `-β` for any other (never `-∞`: a callsign outside the book can always win
//! with acoustic evidence), plus `γ` for a callsign heard earlier on the channel and `δ` for one
//! that fits the zone received in the exchange.
//!
//! This is a *view*, like [`crate::CallTracker`]: the transcript is not changed. A candidate has
//! one of three states: *heard* (equal to a reading), *supported* (heard, and in the book or read
//! in at least two repetitions) or *suggested* (equal to no reading: it won by the sum of the
//! evidence). A suggested candidate is only listed with at least two readings or `p >= 0.9`.
//! The scoring is meant to run outside the audio thread.

use crate::beam::{beam_search, ctc_log_prob, NullScorer};
use crate::calls::CallBook;
use cw_core::consts::VOCAB;
use cw_core::score::{callsign_shaped, edit_distance};
use cw_core::token::{decode, encode, BLANK, SPACE};
use serde::{Deserialize, Serialize};

/// Output frames per second (stride 4 of the 250 feature frames per second).
const OUT_FPS: f64 = 62.5;

/// Settings of the posterior.
#[derive(Clone, Debug, PartialEq)]
pub struct PosteriorConfig {
    /// Penalty (nats) of a callsign that is not in the book.
    pub beta: f32,
    /// Bonus (nats) of a callsign heard earlier on the channel.
    pub gamma: f32,
    /// Bonus (nats) of a callsign that fits the zone received in the exchange.
    pub delta: f32,
    /// Frames added before the first and after the last character of a word to cut its segment.
    pub margin_frames: usize,
    /// Book callsigns within this many edits of a reading or a variant are candidates.
    pub book_edit: usize,
    /// At most this many book callsigns are added as candidates.
    pub max_book_candidates: usize,
    /// Readings at most this many edits apart may be repeats of one callsign.
    pub group_edit: usize,
    /// Largest frequency distance (Hz) between two readings of a group.
    pub group_freq_hz: f64,
    /// Largest time gap (s) between two readings of a group.
    pub group_gap_s: f64,
    /// At most this many candidates are listed.
    pub max_listed: usize,
    /// A suggested candidate needs at least this many readings in the group ...
    pub suggest_min_readings: usize,
    /// ... or at least this `p`.
    pub suggest_min_p: f32,
    /// Maps the softmax to a calibrated degree (fitted on tuning clips); `None` leaves it as is.
    pub calibration: Option<Calibration>,
}

impl Default for PosteriorConfig {
    fn default() -> Self {
        PosteriorConfig {
            beta: 2.0,
            gamma: 1.0,
            delta: 1.0,
            margin_frames: 6,
            book_edit: 2,
            max_book_candidates: 200,
            group_edit: 2,
            group_freq_hz: 50.0,
            group_gap_s: 60.0,
            max_listed: 5,
            suggest_min_readings: 2,
            suggest_min_p: 0.9,
            calibration: None,
        }
    }
}

/// A monotone map from the softmax `p` to the observed share of correct best candidates
/// (isotonic regression on tuning data): a table of blocks, each with its largest `p` and value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Calibration {
    /// Largest `p` of each block, ascending.
    pub upper: Vec<f32>,
    /// Share of correct best candidates of each block, ascending.
    pub value: Vec<f32>,
}

impl Calibration {
    /// Fits the table to `(p, correct)` pairs (pairs with a `p` outside 0..=1 are ignored) with
    /// the pool-adjacent-violators algorithm. Pairs with the same `p` form one starting block
    /// (T37.5), so the result does not depend on their order. No data gives the identity map.
    pub fn fit(pairs: &[(f32, bool)]) -> Calibration {
        let mut v: Vec<(f32, bool)> = pairs
            .iter()
            .copied()
            .filter(|(p, _)| p.is_finite() && (0.0..=1.0).contains(p))
            .collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        // (sum of outcomes, count, largest p); equal values of p start as one block
        let mut groups: Vec<(f64, f64, f32)> = Vec::new();
        for (p, ok) in v {
            let hit = f64::from(u8::from(ok));
            match groups.last_mut() {
                Some(last) if last.2 == p => {
                    last.0 += hit;
                    last.1 += 1.0;
                }
                _ => groups.push((hit, 1.0, p)),
            }
        }
        let mut blocks: Vec<(f64, f64, f32)> = Vec::new();
        for g in groups {
            blocks.push(g);
            while blocks.len() >= 2 {
                let (b, a) = (blocks[blocks.len() - 1], blocks[blocks.len() - 2]);
                if a.0 / a.1 > b.0 / b.1 {
                    blocks.truncate(blocks.len() - 2);
                    blocks.push((a.0 + b.0, a.1 + b.1, b.2));
                } else {
                    break;
                }
            }
        }
        Calibration {
            upper: blocks.iter().map(|b| b.2).collect(),
            value: blocks.iter().map(|b| (b.0 / b.1) as f32).collect(),
        }
    }

    /// The calibrated degree for `p`: the value of the first block whose largest `p` is not below
    /// it (the last block above the data). An empty table is the identity.
    pub fn apply(&self, p: f32) -> f32 {
        if self.upper.is_empty() || self.upper.len() != self.value.len() {
            return p;
        }
        let i = self.upper.partition_point(|&u| u < p);
        self.value[i.min(self.value.len() - 1)]
    }
}

/// A word of the greedy reading of a transmission.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordSpan {
    /// Tokens of the word.
    pub tokens: Vec<u8>,
    /// Text of the word.
    pub text: String,
    /// Frame of the first character.
    pub first: usize,
    /// Last frame of the last character (the last frame of its run).
    pub last: usize,
}

/// The words of the greedy reading of `T x VOCAB` rows (argmax per frame, lowest index on ties,
/// repeats collapsed, blank frames separate equal neighbours), split at the space token, each
/// with the frames of its first and last character. Only words with the shape of a callsign.
pub fn words_of_rows(rows: &[f32]) -> Vec<WordSpan> {
    // (token, first frame, last frame) of every character
    let mut chars: Vec<(u8, usize, usize)> = Vec::new();
    let mut prev = usize::MAX;
    for (t, r) in rows.as_chunks::<VOCAB>().0.iter().enumerate() {
        let mut best = 0usize;
        for (i, &v) in r.iter().enumerate() {
            if v > r[best] {
                best = i;
            }
        }
        if best != usize::from(BLANK) {
            match chars.last_mut() {
                Some(c) if best == prev => c.2 = t,
                _ => chars.push((best as u8, t, t)),
            }
        }
        prev = best;
    }
    let mut out = Vec::new();
    for w in chars.split(|c| c.0 == SPACE) {
        let (Some(first), Some(last)) = (w.first(), w.last()) else {
            continue;
        };
        let tokens: Vec<u8> = w.iter().map(|c| c.0).collect();
        let text = decode(&tokens);
        if callsign_shaped(&text) {
            out.push(WordSpan {
                tokens,
                text,
                first: first.1,
                last: last.2,
            });
        }
    }
    out
}

/// One reading of a callsign with the log-probability rows of its segment.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// The text of the word.
    pub text: String,
    /// Frequency of the channel (Hz).
    pub freq_hz: f64,
    /// Time of the first character (s).
    pub t_s: f64,
    /// `T x VOCAB` log-probability rows from `margin` frames before the first character to
    /// `margin` frames after the last one, cut to the transmission.
    pub segment: Vec<f32>,
}

/// The readings of one transmission: every callsign-shaped word of its greedy reading with its
/// segment (`margin` frames on both sides, cut to the transmission). `t0_s` is the time of the
/// first output frame of `rows`.
pub fn readings_of_rows(rows: &[f32], freq_hz: f64, t0_s: f64, margin: usize) -> Vec<Reading> {
    let frames = rows.len() / VOCAB;
    words_of_rows(rows)
        .into_iter()
        .map(|w| {
            let a = w.first.saturating_sub(margin);
            let b = (w.last + 1 + margin).min(frames);
            Reading {
                text: w.text,
                freq_hz,
                t_s: t0_s + w.first as f64 / OUT_FPS,
                segment: rows[a * VOCAB..b * VOCAB].to_vec(),
            }
        })
        .collect()
}

/// Callsign-shaped words of the `n_best` best hypotheses of a CTC beam search of `rows` (acoustic
/// score only), distinct, in the order of the hypotheses: the variants the greedy reading missed.
pub fn beam_variants(rows: &[f32], width: usize, n_best: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for h in beam_search(rows, width, n_best, &NullScorer) {
        for w in decode(&h.tokens).split(' ') {
            if callsign_shaped(w) && !out.iter().any(|o| o == w) {
                out.push(w.to_string());
            }
        }
    }
    out
}

/// One callsign-shaped word of the acoustic n-best list of a transmission (P2, [`beam_word_ranks`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NbestWord {
    /// The word.
    pub w: String,
    /// Rank (0 = the best) of the first hypothesis that has the word.
    pub rank: usize,
    /// Acoustic loss of that hypothesis: `log_am` of the best hypothesis minus its own (0 for the
    /// best, never negative).
    pub loss: f32,
}

/// The acoustic n-best list of a transmission as words (P2, [`beam_word_ranks`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NbestWords {
    /// Hypotheses the search gave (at most `n_best`; fewer for a short transmission).
    pub hyps: usize,
    /// `log_am` of the best hypothesis (`None` without any).
    pub best_log_am: Option<f32>,
    /// The words, as [`beam_variants`] lists them (distinct, in the order of the hypotheses), each
    /// with the rank and loss of the first hypothesis that has it.
    pub words: Vec<NbestWord>,
}

/// [`beam_variants`] with the rank and the acoustic loss of every word (P2): the same CTC beam
/// search of `rows` (acoustic score only, no language model, no book), the same words in the same
/// order.
pub fn beam_word_ranks(rows: &[f32], width: usize, n_best: usize) -> NbestWords {
    let hyps = beam_search(rows, width, n_best, &NullScorer);
    let best = hyps.first().map(|h| h.log_am);
    let mut words: Vec<NbestWord> = Vec::new();
    for (rank, h) in hyps.iter().enumerate() {
        for w in decode(&h.tokens).split(' ') {
            if callsign_shaped(w) && !words.iter().any(|o| o.w == w) {
                words.push(NbestWord {
                    w: w.to_string(),
                    rank,
                    loss: best.map_or(0.0, |b| b - h.log_am),
                });
            }
        }
    }
    NbestWords {
        hyps: hyps.len(),
        best_log_am: best,
        words,
    }
}

/// Groups readings that look like repeats of one callsign: frequency within
/// `cfg.group_freq_hz`, time gap at most `cfg.group_gap_s` to the latest member, and at most
/// `cfg.group_edit` edits to some member. Returns the indices of the readings of each group, in
/// order of the first member; a reading joins the first group that fits.
pub fn group_readings(readings: &[Reading], cfg: &PosteriorConfig) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut order: Vec<usize> = (0..readings.len()).collect();
    order.sort_by(|&a, &b| readings[a].t_s.total_cmp(&readings[b].t_s));
    for i in order {
        let r = &readings[i];
        let fit = groups.iter().position(|g| {
            let latest = g.iter().map(|&j| readings[j].t_s).fold(f64::MIN, f64::max);
            (r.t_s - latest).abs() <= cfg.group_gap_s
                && g.iter().any(|&j| {
                    (readings[j].freq_hz - r.freq_hz).abs() <= cfg.group_freq_hz
                        && edit_distance(readings[j].text.as_bytes(), r.text.as_bytes())
                            <= cfg.group_edit
                })
        });
        match fit {
            Some(k) => groups[k].push(i),
            None => groups.push(vec![i]),
        }
    }
    for g in &mut groups {
        g.sort_unstable();
    }
    groups
}

/// What the callsign is in relation to the readings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandState {
    /// Equal to at least one reading.
    Heard,
    /// Heard, and in the book or read in at least two repetitions.
    Supported,
    /// Equal to no reading: it won by the sum of the evidence.
    Suggested,
}

/// One candidate of a group.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    /// The callsign.
    pub text: String,
    /// Posterior in the candidate set, after the calibration if the config has one.
    pub p: f32,
    /// The softmax before the calibration.
    pub p_raw: f32,
    /// State.
    pub state: CandState,
    /// Whether the book has it.
    pub in_book: bool,
    /// The distinct readings of the group ("heard as: ...").
    pub heard_as: Vec<String>,
}

/// The listed candidates of one group.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupPosterior {
    /// Number of readings in the group.
    pub readings: usize,
    /// Candidates, best first (at most `max_listed`).
    pub candidates: Vec<Candidate>,
}

/// What is known about the channel before the group: callsigns heard earlier (they become
/// candidates and get `γ`) and callsigns that fit the received zone (they get `δ`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PriorHints {
    /// Callsigns heard earlier on this channel (ten minutes).
    pub heard: Vec<String>,
    /// Callsigns whose country agrees with the zone of the exchange.
    pub zone_ok: Vec<String>,
}

/// The posterior of callsign candidates.
pub struct CallPosterior<'a> {
    book: &'a CallBook,
    cfg: PosteriorConfig,
}

/// Longest string [`within_edit`] handles without a fallback to the plain edit distance.
const WITHIN_MAX: usize = 32;

/// `Some(distance)` when `a` and `b` are at most `k` edits apart (Levenshtein, no allocation; a
/// row whose minimum exceeds `k` ends the computation).
fn within_edit(a: &[u8], b: &[u8], k: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > k {
        return None;
    }
    if a.len() > WITHIN_MAX || b.len() > WITHIN_MAX {
        let d = edit_distance(a, b);
        return (d <= k).then_some(d);
    }
    let mut prev = [0usize; WITHIN_MAX + 1];
    let mut cur = [0usize; WITHIN_MAX + 1];
    for (j, p) in prev.iter_mut().enumerate().take(b.len() + 1) {
        *p = j;
    }
    for (i, &x) in a.iter().enumerate() {
        cur[0] = i + 1;
        let mut row_min = cur[0];
        for (j, &y) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(x != y);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
            row_min = row_min.min(cur[j + 1]);
        }
        if row_min > k {
            return None;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    let d = prev[b.len()];
    (d <= k).then_some(d)
}

impl<'a> CallPosterior<'a> {
    /// A posterior over callsigns with the given book and settings.
    pub fn new(book: &'a CallBook, cfg: PosteriorConfig) -> Self {
        CallPosterior { book, cfg }
    }

    /// The settings.
    pub fn config(&self) -> &PosteriorConfig {
        &self.cfg
    }

    /// The candidate set of a group, in a fixed order: the readings, the variants, the callsigns
    /// of `hints.heard`, then book callsigns within `book_edit` edits of a reading or a variant
    /// (at most `max_book_candidates`; the nearest to any reading first, then the nearest to all
    /// readings, then alphabetical).
    pub fn candidate_texts(
        &self,
        readings: &[&Reading],
        variants: &[String],
        hints: &PriorHints,
    ) -> Vec<String> {
        let mut set: Vec<String> = Vec::new();
        let add = |t: &str, set: &mut Vec<String>| {
            if !t.is_empty() && !set.iter().any(|s| s == t) {
                set.push(t.to_string());
            }
        };
        for r in readings {
            add(&r.text, &mut set);
        }
        for v in variants {
            add(v, &mut set);
        }
        for h in &hints.heard {
            add(h, &mut set);
        }
        let mut anchor_texts: Vec<String> = Vec::new();
        for r in readings {
            if !anchor_texts.contains(&r.text) {
                anchor_texts.push(r.text.clone());
            }
        }
        let reading_texts = anchor_texts.clone();
        for v in variants {
            if !anchor_texts.contains(v) {
                anchor_texts.push(v.clone());
            }
        }
        // (nearest to any anchor, sum over the readings, text)
        let mut near: Vec<(usize, usize, &str)> = Vec::new();
        for c in self.book.iter() {
            let cb = c.as_bytes();
            let mut nearest = usize::MAX;
            for a in &anchor_texts {
                if let Some(d) = within_edit(a.as_bytes(), cb, self.cfg.book_edit) {
                    nearest = nearest.min(d);
                }
            }
            if nearest <= self.cfg.book_edit {
                let sum: usize = reading_texts
                    .iter()
                    .map(|a| edit_distance(a.as_bytes(), cb))
                    .sum();
                near.push((nearest, sum, c));
            }
        }
        near.sort();
        for (_, _, c) in near.into_iter().take(self.cfg.max_book_candidates) {
            add(c, &mut set);
        }
        set
    }

    /// The posterior of one group of readings. `variants` are extra candidate texts (see
    /// [`beam_variants`]). Candidates are scored on every segment of the group; the list is
    /// sorted by `p`, a suggested candidate is dropped unless the group has at least
    /// `suggest_min_readings` readings or its `p` is at least `suggest_min_p`.
    pub fn group_posterior(
        &self,
        group: &[&Reading],
        variants: &[String],
        hints: &PriorHints,
    ) -> GroupPosterior {
        let n = group.len();
        let texts = self.candidate_texts(group, variants, hints);
        let mut scored: Vec<(String, f64)> = Vec::new();
        for t in texts {
            let Ok(tokens) = encode(&t) else {
                continue;
            };
            let mut prior = if self.book.contains(&t) {
                0.0
            } else {
                -f64::from(self.cfg.beta)
            };
            if hints.heard.contains(&t) {
                prior += f64::from(self.cfg.gamma);
            }
            if hints.zone_ok.contains(&t) {
                prior += f64::from(self.cfg.delta);
            }
            let mut s = prior;
            for r in group {
                s += f64::from(ctc_log_prob(&r.segment, &tokens));
            }
            if s.is_finite() {
                scored.push((t, s));
            }
        }
        let max = scored.iter().map(|x| x.1).fold(f64::NEG_INFINITY, f64::max);
        if !max.is_finite() {
            return GroupPosterior {
                readings: n,
                candidates: Vec::new(),
            };
        }
        let z: f64 = scored.iter().map(|x| (x.1 - max).exp()).sum();
        let mut heard_as: Vec<String> = Vec::new();
        for r in group {
            if !heard_as.contains(&r.text) {
                heard_as.push(r.text.clone());
            }
        }
        let mut cands: Vec<Candidate> = scored
            .iter()
            .map(|(t, s)| {
                let p_raw = ((s - max).exp() / z) as f32;
                let p = self
                    .cfg
                    .calibration
                    .as_ref()
                    .map_or(p_raw, |c| c.apply(p_raw));
                let equal = group.iter().filter(|r| &r.text == t).count();
                let in_book = self.book.contains(t);
                let state = if equal == 0 {
                    CandState::Suggested
                } else if in_book || equal >= 2 {
                    CandState::Supported
                } else {
                    CandState::Heard
                };
                Candidate {
                    text: t.clone(),
                    p,
                    p_raw,
                    state,
                    in_book,
                    heard_as: heard_as.clone(),
                }
            })
            .collect();
        cands.sort_by(|a, b| {
            b.p_raw
                .total_cmp(&a.p_raw)
                .then_with(|| a.text.cmp(&b.text))
        });
        cands.retain(|c| {
            c.state != CandState::Suggested
                || n >= self.cfg.suggest_min_readings
                || c.p >= self.cfg.suggest_min_p
        });
        cands.truncate(self.cfg.max_listed);
        GroupPosterior {
            readings: n,
            candidates: cands,
        }
    }

    /// Groups `readings` ([`group_readings`]) and gives the posterior of every group with at
    /// least one listed candidate, the group with the most readings first (then the one whose
    /// best candidate has the higher `p`).
    pub fn analyze(
        &self,
        readings: &[Reading],
        variants: &[String],
        hints: &PriorHints,
    ) -> Vec<GroupPosterior> {
        let mut out: Vec<GroupPosterior> = group_readings(readings, &self.cfg)
            .iter()
            .map(|g| {
                let members: Vec<&Reading> = g.iter().map(|&i| &readings[i]).collect();
                self.group_posterior(&members, variants, hints)
            })
            .filter(|g| !g.candidates.is_empty())
            .collect();
        out.sort_by(|a, b| {
            b.readings.cmp(&a.readings).then_with(|| {
                let pa = a.candidates.first().map_or(0.0, |c| c.p_raw);
                let pb = b.candidates.first().map_or(0.0, |c| c.p_raw);
                pb.total_cmp(&pa)
            })
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;

    fn tok(s: &str) -> u8 {
        encode(s).unwrap()[0]
    }

    /// A row with the given token probabilities; the rest is blank (at least 1e-6).
    fn row(p: &[(u8, f64)]) -> Vec<f32> {
        let mut r = vec![-30.0f32; VOCAB];
        let rest: f64 = 1.0 - p.iter().map(|x| x.1).sum::<f64>();
        r[0] = rest.max(1e-6).ln() as f32;
        for &(t, v) in p {
            r[usize::from(t)] = v.ln() as f32;
        }
        r
    }

    /// Rows of a callsign: every character two frames and a blank frame; a character may be
    /// uncertain between two tokens. Silence of `lead` frames before and after.
    fn call_rows(chars: &[Vec<(char, f64)>], lead: usize) -> Vec<f32> {
        let mut rows: Vec<f32> = Vec::new();
        let blank = row(&[]);
        for _ in 0..lead {
            rows.extend(&blank);
        }
        for c in chars {
            let r = row(&c
                .iter()
                .map(|&(ch, p)| (tok(&ch.to_string()), p))
                .collect::<Vec<_>>());
            rows.extend(&r);
            rows.extend(&r);
            rows.extend(&blank);
        }
        for _ in 0..lead {
            rows.extend(&blank);
        }
        rows
    }

    fn sure(s: &str) -> Vec<Vec<(char, f64)>> {
        s.chars().map(|c| vec![(c, 0.98)]).collect()
    }

    /// `SP9A?C` with an uncertain fifth character: `a` with `pa`, `b` with `pb`.
    fn uncertain(a: char, pa: f64, b: char, pb: f64) -> Vec<Vec<(char, f64)>> {
        let mut v = sure("SP9A");
        v.push(vec![(a, pa), (b, pb)]);
        v.extend(sure("C"));
        v
    }

    fn readings(rows: &[f32], t0: f64) -> Vec<Reading> {
        readings_of_rows(rows, 600.0, t0, 6)
    }

    fn book(calls: &[&str]) -> CallBook {
        CallBook::from_calls(calls.iter().map(|s| s.to_string()))
    }

    #[test]
    fn default_settings_are_the_plan_values() {
        let c = PosteriorConfig::default();
        assert_eq!((c.beta, c.gamma, c.delta), (2.0, 1.0, 1.0));
        assert_eq!(
            (c.margin_frames, c.max_book_candidates, c.max_listed),
            (6, 200, 5)
        );
        assert!(c.calibration.is_none());
    }

    #[test]
    fn words_of_rows_finds_the_callsign_shaped_words_with_their_frames() {
        let mut rows = call_rows(&sure("CQ"), 3);
        let space = row(&[(SPACE, 0.98)]);
        rows.extend(&space);
        let first = rows.len() / VOCAB;
        rows.extend(call_rows(&sure("SP9ABC"), 3));
        let words = words_of_rows(&rows);
        // CQ has no digit: not callsign-shaped
        assert_eq!(words.len(), 1, "{words:?}");
        assert_eq!(words[0].text, "SP9ABC");
        assert_eq!(words[0].first, first + 3);
        assert_eq!(words[0].last, first + 3 + 5 * 3 + 1);
        assert!(words_of_rows(&[]).is_empty());
    }

    #[test]
    fn readings_cut_the_segment_with_a_margin_inside_the_transmission() {
        let rows = call_rows(&sure("SP9ABC"), 3);
        let frames = rows.len() / VOCAB;
        let r = readings_of_rows(&rows, 600.0, 10.0, 6);
        assert_eq!(r.len(), 1);
        // 3 frames of silence before: the margin of 6 is cut at the start of the transmission
        assert_eq!(r[0].segment.len() / VOCAB, frames);
        let r2 = readings_of_rows(&rows, 600.0, 10.0, 1);
        assert_eq!(r2[0].segment.len() / VOCAB, 6 * 3 - 1 + 2);
        assert!((r[0].t_s - (10.0 + 3.0 / OUT_FPS)).abs() < 1e-9);
    }

    #[test]
    fn beam_variants_list_callsign_shaped_words_of_the_best_hypotheses() {
        let rows = call_rows(&uncertain('B', 0.5, '8', 0.4), 3);
        let v = beam_variants(&rows, 16, 10);
        assert_eq!(v[0], "SP9ABC");
        assert!(v.contains(&"SP9A8C".to_string()), "{v:?}");
        let mut seen = v.clone();
        seen.dedup();
        assert_eq!(seen.len(), v.len());
        assert!(beam_variants(&[], 16, 10).is_empty());
    }

    #[test]
    fn beam_word_ranks_gives_the_words_of_beam_variants_with_rank_and_loss() {
        let rows = call_rows(&uncertain('B', 0.5, '8', 0.4), 3);
        for (width, n) in [(16, 10), (64, 50), (4, 2)] {
            let r = beam_word_ranks(&rows, width, n);
            let texts: Vec<String> = r.words.iter().map(|w| w.w.clone()).collect();
            assert_eq!(texts, beam_variants(&rows, width, n));
            assert!(r.hyps >= 1 && r.hyps <= n);
        }
        let r = beam_word_ranks(&rows, 64, 50);
        assert_eq!((r.words[0].w.as_str(), r.words[0].rank), ("SP9ABC", 0));
        assert!(r.words[0].loss.abs() < 1e-6);
        let alt = r
            .words
            .iter()
            .find(|w| w.w == "SP9A8C")
            .expect("the variant");
        assert!(alt.rank >= 1);
        // the loss is that of the hypothesis: ln(0.5) - ln(0.4) per frame of the uncertain character, positive
        assert!(alt.loss > 0.0, "{alt:?}");
        // ranks and losses never go down along the list
        for p in r.words.windows(2) {
            assert!(p[0].rank <= p[1].rank && p[0].loss <= p[1].loss + 1e-6);
        }
        let empty = beam_word_ranks(&[], 64, 50);
        assert!(empty.words.is_empty());
    }

    #[test]
    fn readings_of_one_callsign_form_a_group_and_distant_ones_do_not() {
        let cfg = PosteriorConfig::default();
        let rd = |text: &str, f: f64, t: f64| Reading {
            text: text.into(),
            freq_hz: f,
            t_s: t,
            segment: Vec::new(),
        };
        let rs = vec![
            rd("SP9ABC", 600.0, 1.0),
            rd("SP9AZC", 610.0, 5.0),
            rd("DL1XYZ", 600.0, 6.0),
            rd("SP9ABC", 700.0, 7.0),
            rd("SP9ABC", 600.0, 200.0),
        ];
        let g = group_readings(&rs, &cfg);
        assert_eq!(g, vec![vec![0, 1], vec![2], vec![3], vec![4]]);
        assert!(group_readings(&[], &cfg).is_empty());
    }

    #[test]
    fn two_uncertain_different_readings_add_up_to_the_common_callsign() {
        // the fifth character: B 0.5 / 8 0.4 in the first repetition, Z 0.5 / 8 0.4 in the second
        let mut rows = call_rows(&uncertain('B', 0.5, '8', 0.4), 3);
        let mut rs = readings(&rows, 0.0);
        let rows2 = call_rows(&uncertain('Z', 0.5, '8', 0.4), 3);
        rs.extend(readings(&rows2, 10.0));
        rows.extend(&rows2);
        assert_eq!(
            rs.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            ["SP9ABC", "SP9AZC"]
        );
        let b = book(&["SP9A8C", "DL1XYZ"]);
        let post = CallPosterior::new(&b, PosteriorConfig::default());
        let out = post.analyze(&rs, &[], &PriorHints::default());
        assert_eq!(out.len(), 1);
        let top = &out[0].candidates[0];
        assert_eq!(top.text, "SP9A8C");
        assert!(top.p > 0.6, "{}", top.p);
        // equal to no reading: suggested, with the readings listed
        assert_eq!(top.state, CandState::Suggested);
        assert_eq!(
            top.heard_as,
            vec!["SP9ABC".to_string(), "SP9AZC".to_string()]
        );
        // either reading alone would have won in its own repetition
        let alone = post.analyze(&rs[..1], &[], &PriorHints::default());
        assert_ne!(alone[0].candidates[0].p_raw, top.p_raw);
    }

    #[test]
    fn a_callsign_outside_the_book_with_a_sharp_posterior_beats_a_book_neighbour() {
        let rows = call_rows(&sure("SP9ABX"), 3);
        let rs = readings(&rows, 0.0);
        let b = book(&["SP9ABC", "SP9ABD"]);
        let post = CallPosterior::new(&b, PosteriorConfig::default());
        let out = post.analyze(&rs, &[], &PriorHints::default());
        let top = &out[0].candidates[0];
        assert_eq!(top.text, "SP9ABX");
        assert!(!top.in_book && top.state == CandState::Heard);
        assert!(top.p > 0.99);
        // the neighbours are candidates, but far behind
        assert!(
            out[0].candidates.iter().any(|c| c.text == "SP9ABC") || out[0].candidates.len() == 1
        );
    }

    #[test]
    fn a_suggested_candidate_needs_two_readings_or_a_high_p() {
        // one reading, B 0.5 / 8 0.45: the book callsign SP9A8C wins the sum but equals no reading
        let rows = call_rows(&uncertain('B', 0.5, '8', 0.45), 3);
        let rs = readings(&rows, 0.0);
        let b = book(&["SP9A8C"]);
        let post = CallPosterior::new(&b, PosteriorConfig::default());
        let out = post.analyze(&rs, &[], &PriorHints::default());
        assert!(out[0]
            .candidates
            .iter()
            .all(|c| c.state != CandState::Suggested));
        assert_eq!(out[0].candidates[0].text, "SP9ABC");
        // with a very low penalty of the reading's text nothing else changes the rule: p >= 0.9
        let cfg = PosteriorConfig {
            suggest_min_p: 0.3,
            ..PosteriorConfig::default()
        };
        let out = CallPosterior::new(&b, cfg).analyze(&rs, &[], &PriorHints::default());
        assert_eq!(out[0].candidates[0].text, "SP9A8C");
        assert_eq!(out[0].candidates[0].state, CandState::Suggested);
    }

    #[test]
    fn a_reading_in_the_book_or_repeated_is_supported() {
        let rows = call_rows(&sure("SP9ABC"), 3);
        let mut rs = readings(&rows, 0.0);
        let b = book(&["SP9ABC"]);
        let post = CallPosterior::new(&b, PosteriorConfig::default());
        let out = post.analyze(&rs, &[], &PriorHints::default());
        assert_eq!(out[0].candidates[0].state, CandState::Supported);
        // outside the book: heard once, supported when repeated
        let empty = CallBook::default();
        let post = CallPosterior::new(&empty, PosteriorConfig::default());
        assert_eq!(
            post.analyze(&rs, &[], &PriorHints::default())[0].candidates[0].state,
            CandState::Heard
        );
        rs.extend(readings(&rows, 10.0));
        let out = post.analyze(&rs, &[], &PriorHints::default());
        assert_eq!(out[0].readings, 2);
        assert_eq!(out[0].candidates[0].state, CandState::Supported);
    }

    #[test]
    fn the_priors_move_the_posterior_by_their_nats() {
        // B 0.5 / 8 0.5: a tie of the evidence, decided by the prior alone
        let rows = call_rows(&uncertain('B', 0.49, '8', 0.49), 3);
        let rs = readings(&rows, 0.0);
        let empty = CallBook::default();
        let cfg = PosteriorConfig {
            suggest_min_readings: 1,
            ..PosteriorConfig::default()
        };
        let post = CallPosterior::new(&empty, cfg.clone());
        let none = PriorHints::default();
        let base = post.analyze(&rs, &["SP9A8C".to_string()], &none);
        let p = |g: &[GroupPosterior], t: &str| {
            g[0].candidates
                .iter()
                .find(|c| c.text == t)
                .map(|c| c.p_raw)
                .unwrap()
        };
        let (pb, p8) = (p(&base, "SP9ABC"), p(&base, "SP9A8C"));
        assert!((pb - p8).abs() < 0.05, "{pb} {p8}");
        let heard = PriorHints {
            heard: vec!["SP9A8C".to_string()],
            zone_ok: Vec::new(),
        };
        let g = post.analyze(&rs, &[], &heard);
        let ratio = f64::from(p(&g, "SP9A8C") / p(&g, "SP9ABC"));
        assert!((ratio.ln() - 1.0).abs() < 0.2, "{ratio}"); // γ = 1 nat
        let zone = PriorHints {
            heard: Vec::new(),
            zone_ok: vec!["SP9ABC".to_string()],
        };
        let g = post.analyze(&rs, &["SP9A8C".to_string()], &zone);
        let ratio = f64::from(p(&g, "SP9ABC") / p(&g, "SP9A8C"));
        assert!((ratio.ln() - 1.0).abs() < 0.2, "{ratio}"); // δ = 1 nat
                                                            // the book prior: SP9A8C in the book, SP9ABC not: β = 2 nats for the other
        let b = book(&["SP9A8C"]);
        let g = CallPosterior::new(&b, cfg.clone()).analyze(&rs, &[], &none);
        let ratio = f64::from(p(&g, "SP9A8C") / p(&g, "SP9ABC"));
        assert!((ratio.ln() - 2.0).abs() < 0.2, "{ratio}");
    }

    #[test]
    fn the_book_candidates_are_limited_and_ordered_by_nearness() {
        let rows = call_rows(&sure("SP9ABC"), 3);
        let rs = readings(&rows, 0.0);
        let mut calls: Vec<String> = (0..300).map(|i| format!("SP9A{}C", i % 10)).collect();
        calls.extend(
            (0..300).map(|i| format!("XP9A{}{}", i % 10, (b'A' + (i / 10 % 26) as u8) as char)),
        );
        calls.push("SP9ABC".to_string());
        calls.push("ZZ1ZZZ".to_string());
        let b = CallBook::from_calls(calls);
        let cfg = PosteriorConfig {
            max_book_candidates: 20,
            ..PosteriorConfig::default()
        };
        let post = CallPosterior::new(&b, cfg);
        let refs: Vec<&Reading> = rs.iter().collect();
        let set = post.candidate_texts(&refs, &[], &PriorHints::default());
        assert!(set.len() <= 21, "{}", set.len());
        assert_eq!(set[0], "SP9ABC");
        assert!(!set.contains(&"ZZ1ZZZ".to_string()));
        // the nearest first: SP9A?C (1 edit) come before XP9A?? (2 edits)
        assert!(set[1..11].iter().all(|c| c.starts_with("SP9A")), "{set:?}");
        assert!(set[11..].iter().all(|c| c.starts_with("XP9A")), "{set:?}");
        // deterministic
        assert_eq!(
            set,
            post.candidate_texts(&refs, &[], &PriorHints::default())
        );
    }

    #[test]
    fn nothing_is_listed_without_a_readable_candidate() {
        let b = CallBook::default();
        let post = CallPosterior::new(&b, PosteriorConfig::default());
        assert!(post.analyze(&[], &[], &PriorHints::default()).is_empty());
        // a segment of NaN rows scores nothing
        let rs = vec![Reading {
            text: "SP9ABC".into(),
            freq_hz: 600.0,
            t_s: 0.0,
            segment: vec![f32::NAN; VOCAB * 10],
        }];
        assert!(post.analyze(&rs, &[], &PriorHints::default()).is_empty());
        let g = post.group_posterior(&[], &[], &PriorHints::default());
        assert_eq!(g.readings, 0);
        assert!(g.candidates.is_empty());
    }

    #[test]
    fn calibration_is_monotone_and_maps_to_the_observed_share() {
        let mut pairs = Vec::new();
        for i in 0..100 {
            // p = 0.9 but right only 60% of the time; p = 0.1 right 20%
            pairs.push((0.9, i % 5 < 3));
            pairs.push((0.1, i % 5 == 0));
        }
        pairs.push((f32::NAN, true));
        let cal = Calibration::fit(&pairs);
        assert!((cal.apply(0.9) - 0.6).abs() < 1e-6);
        assert!((cal.apply(0.1) - 0.2).abs() < 1e-6);
        assert!((cal.apply(0.5) - 0.6).abs() < 1e-6); // between the data: the next block
        assert!((cal.apply(1.0) - 0.6).abs() < 1e-6); // above the data: the last block
        assert!(cal.value.windows(2).all(|w| w[0] <= w[1]));
        // violators are pooled: a decreasing share becomes one block
        let c2 = Calibration::fit(&[(0.2, true), (0.8, false)]);
        assert_eq!(c2.value, vec![0.5]);
        // T37.5: equal p are one block whatever their order
        for pairs in [[(1.0, false), (1.0, true)], [(1.0, true), (1.0, false)]] {
            let c = Calibration::fit(&pairs);
            assert_eq!(c.value, vec![0.5], "{pairs:?}");
            assert!((c.apply(1.0) - 0.5).abs() < 1e-6);
        }
        assert_eq!(Calibration::fit(&[]).apply(0.42), 0.42);
        let json = serde_json::to_string(&cal).unwrap();
        assert_eq!(serde_json::from_str::<Calibration>(&json).unwrap(), cal);
    }

    #[test]
    fn calibration_does_not_depend_on_the_order_of_the_pairs() {
        // T37.5: many ties at p = 1, as in the T21.7 calibration; every rotation of the input
        // gives the same table
        let mut pairs: Vec<(f32, bool)> = (0..40).map(|i| (1.0, i % 7 != 0)).collect();
        pairs.extend((0..30).map(|i| (0.5, i % 3 == 0)));
        pairs.extend((0..20).map(|i| (0.8, i % 4 != 0)));
        let first = Calibration::fit(&pairs);
        for k in 1..pairs.len() {
            pairs.rotate_left(1);
            assert_eq!(Calibration::fit(&pairs), first, "rotation {k}");
        }
        assert!((first.apply(1.0) - 34.0 / 40.0).abs() < 1e-6, "{first:?}");
        assert!(first.value.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn a_calibration_in_the_config_changes_p_and_the_listing_rule() {
        let rows = call_rows(&uncertain('B', 0.5, '8', 0.45), 3);
        let rs = readings(&rows, 0.0);
        let b = book(&["SP9A8C"]);
        let cal = Calibration {
            upper: vec![1.0],
            value: vec![0.95],
        };
        let cfg = PosteriorConfig {
            calibration: Some(cal),
            ..PosteriorConfig::default()
        };
        let out = CallPosterior::new(&b, cfg).analyze(&rs, &[], &PriorHints::default());
        // every p is now 0.95 >= 0.9, so the single-reading suggestion is listed
        assert!(out[0]
            .candidates
            .iter()
            .any(|c| c.state == CandState::Suggested));
        assert!(out[0].candidates.iter().all(|c| (c.p - 0.95).abs() < 1e-6));
        assert!(out[0].candidates[0].p_raw < 0.95);
    }

    #[test]
    fn within_edit_bounds_the_distance() {
        assert_eq!(within_edit(b"SP9ABC", b"SP9ABC", 2), Some(0));
        assert_eq!(within_edit(b"SP9ABC", b"SP9AB", 2), Some(1));
        assert_eq!(within_edit(b"SP9ABC", b"SP9XYC", 2), Some(2));
        assert_eq!(within_edit(b"SP9ABC", b"SP9XYZ", 2), None);
        assert_eq!(within_edit(b"SP9ABC", b"SP", 2), None);
        assert_eq!(within_edit(b"", b"AB", 2), Some(2));
        // the same as the plain distance on a few pairs, including a long one
        let long = [b'A'; 40];
        assert_eq!(within_edit(&long, &long, 2), Some(0));
        for (x, y) in [
            ("KA1ABC", "KA1BAC"),
            ("W1AW", "W1AWX"),
            ("DL1XYZ", "SP9ABC"),
        ] {
            let d = edit_distance(x.as_bytes(), y.as_bytes());
            assert_eq!(
                within_edit(x.as_bytes(), y.as_bytes(), 3),
                (d <= 3).then_some(d)
            );
        }
    }
}
