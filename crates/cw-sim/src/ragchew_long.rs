//! The draft suite `ragchew-long-v1-draft` (T48.1): long transmissions of a CW ragchew.
//!
//! `ragchew-open-v1-draft` clips are one over of a few sentences (8 to 25 s of keying). A real
//! ragchew over lasts minutes without a pause of 1.5 s, and the engine's end of transmission is
//! exactly such a pause. This suite sends the same kind of text, from the same corpus
//! ([`crate::ragchew_open::corpus`]: the same templates, slots, names, towns and callsigns), for
//! 120 to 240 s of keying without a gap of 1.2 s or more between two marks.
//!
//! Grid: AWGN conditions of `synthetic-v1/awgn` at the SNRs -9, -3, +3 and +10 dB (indices
//! [`LONG_SNR_IDX`] of `BENCH_SNRS`), speeds 16, 22, 28 and 35 WPM, and two halves, the keying
//! either as in `ragchew-v1` (`machine`) or a hand fist of the existing `Hand` condition of
//! `synthetic-v1` (`fist`, bug or straight key, 50 % each, `dist::sample_fist`), exactly as in
//! `ragchew-open-v1-draft`. The channel (carrier, tuning error, lead-in and lead-out, noise) is that
//! of `open_scenario`.
//!
//! The length is in seconds, not in characters: the keying time of a clip (first mark to last mark)
//! is drawn uniformly from 120 to 240 s from the clip's seed and the text grows by whole sentences
//! until the keying time reaches it. The time is that of the real keying (the same `key_text`
//! draws as `render`, so the hand fist's jitter and speed drift are in it).
//!
//! A hand fist with a long word gap at a low speed could make a pause of 1.5 s or more (16 WPM, 14
//! dits, a gap jitter above 1.5: a pause the decoder takes for the end of the transmission, which
//! this suite does not want). When the longest gap between two marks of a clip reaches
//! [`GAP_TARGET_S`], the clip's word gap (`Fist::word_gap`, in dits) is scaled down so that the
//! longest word gap becomes [`GAP_TARGET_S`], never below the fist's character gap. The reduced
//! value is the one `--dump-clips` writes.
//!
//! The suite is a draft: it may change until a verdict depends on it, then it is frozen under a
//! new name.

use crate::bench::{seeded_scenario, BenchCond};
use crate::dist::sample_fist;
use crate::keying::{key_text, Fist, FistKind};
use crate::profile_text::TrafficText;
use crate::ragchew_open::{
    corpus, draw_slots, fill, finish_text, next_category, Corpus, CLOSING, EXCHANGE, OPENING,
};
use crate::scenario::Scenario;
use cw_core::rng::{mix, Rng};
use cw_core::token::encode_lossy;

/// Name of the suite.
pub const LONG_SUITE: &str = "ragchew-long-v1-draft";
/// Seed base of the machine half (own family, none of the other suites uses it).
pub const LONG_SEED_MACHINE: u64 = 20_261_214;
/// Seed base of the hand half (own family).
pub const LONG_SEED_HAND: u64 = 20_261_215;
/// Speed grid in WPM (the same as `ragchew-open-v1-draft`).
pub const LONG_WPMS: [f64; 4] = [16.0, 22.0, 28.0, 35.0];
/// Indices in `BENCH_SNRS` of the SNRs -9, -3, +3 and +10 dB.
pub const LONG_SNR_IDX: [usize; 4] = [1, 3, 5, 7];
/// Shortest keying time of a clip in seconds (first mark to last mark).
pub const LONG_MIN_S: f64 = 120.0;
/// Longest keying time of a clip in seconds.
pub const LONG_MAX_S: f64 = 240.0;
/// No gap between two marks of a clip reaches this many seconds (the decoder ends a transmission
/// after 1.5 s of silence; the margin keeps a jittered gap clear of it).
pub const LONG_GAP_LIMIT_S: f64 = 1.2;
/// The longest word gap a clip's fist may have after the reduction, in seconds; the reduction
/// starts when the longest gap reaches it.
pub const GAP_TARGET_S: f64 = 1.1;
/// A sentence that would bring the keying time more than this many seconds past the target is
/// replaced by another (up to [`MAX_REJECTS`] times), so that the clips stay within 10 s of their
/// target.
const OVERSHOOT_S: f64 = 10.0;
/// Most sentences tried in place of one that overshoots.
const MAX_REJECTS: usize = 40;
/// The share of the target after which the over turns to its closing words.
const CLOSING_SHARE: f64 = 0.75;

/// Keying time of `text` and its longest gap between two marks, with the random stream `render`
/// gives the keying of a scenario with seed `scenario_seed`.
fn keying_stats(text: &str, fist: &Fist, scenario_seed: u64) -> (f64, f64) {
    let k = key_text(
        &encode_lossy(text),
        fist,
        &mut Rng::from_seed(scenario_seed).fork(1),
    );
    let gap = k
        .marks
        .windows(2)
        .map(|w| w[1].t_on - w[0].t_off)
        .fold(0.0, f64::max);
    (k.duration_s, gap)
}

/// Scales the word gap of `fist` down until the longest gap of the keying of `text` is at most
/// [`GAP_TARGET_S`] (or the word gap is down to the character gap); returns the keying time of
/// `text` with the reduced fist. A gap draw does not depend on the word gap, so one scaling is
/// exact for every word gap; the loop only covers a longest gap that is not a word gap.
fn limit_gaps(text: &str, fist: &mut Fist, scenario_seed: u64) -> f64 {
    for _ in 0..4 {
        let (duration, gap) = keying_stats(text, fist, scenario_seed);
        if gap <= GAP_TARGET_S {
            return duration;
        }
        let scaled = (fist.word_gap * GAP_TARGET_S / gap).max(fist.char_gap);
        if scaled >= fist.word_gap {
            return duration;
        }
        fist.word_gap = scaled;
    }
    keying_stats(text, fist, scenario_seed).0
}

/// The category an over starts in: the opening or the exchange (3 times the weight of a topic),
/// never the closing.
fn first_category(c: &Corpus, rng: &mut Rng) -> usize {
    let w: Vec<f64> = c
        .categories
        .iter()
        .map(|x| {
            if x.0 == CLOSING {
                0.0
            } else if x.0 == OPENING || x.0 == EXCHANGE {
                3.0
            } else {
                1.0
            }
        })
        .collect();
    rng.choose_weighted(&w)
}

/// Whether the template ends the over (`<SK>`, `<KN>`).
fn ends_over(template: &str) -> bool {
    template.ends_with("<SK>") || template.ends_with("<KN>")
}

/// The category after `cat`: as in the course of an over of `ragchew-open-v1-draft`
/// ([`next_category`]), except that the closing words are not entered before `closing_phase` (a
/// closing that would come too early goes to a topic) and are not left after.
fn long_next_category(c: &Corpus, cat: usize, closing_phase: bool, rng: &mut Rng) -> usize {
    let is_closing = |i: usize| c.categories.get(i).is_some_and(|x| x.0 == CLOSING);
    let closing = (0..c.categories.len()).find(|&i| is_closing(i));
    if closing_phase {
        if let Some(i) = closing {
            return i;
        }
    }
    let next = next_category(c, cat, rng);
    if is_closing(next) {
        let topics: Vec<usize> = (0..c.categories.len())
            .filter(|&i| {
                c.categories
                    .get(i)
                    .is_some_and(|x| x.0 != OPENING && x.0 != EXCHANGE && x.0 != CLOSING)
            })
            .collect();
        if topics.is_empty() {
            return cat;
        }
        return *rng.pick(&topics);
    }
    next
}

/// One sentence: the template not used yet in the category `cat` (when none is left, in the
/// categories after it; when none is left anywhere the sentences are used again) that is not in
/// `rejected`. `closing_phase` lets the closing words and sentences that end the over in.
fn pick_template(
    c: &Corpus,
    cat: &mut usize,
    closing_phase: bool,
    used: &mut Vec<&'static str>,
    rejected: &[&'static str],
    rng: &mut Rng,
) -> Option<&'static str> {
    let n = c.categories.len();
    for _ in 0..2 {
        for k in 0..n {
            let i = (*cat + k) % n;
            let (name, templates) = c.categories.get(i)?;
            if *name == CLOSING && !closing_phase {
                continue;
            }
            let free: Vec<&'static str> = templates
                .iter()
                .copied()
                .filter(|t| !used.contains(t) && !rejected.contains(t))
                .filter(|t| closing_phase || !ends_over(t))
                .collect();
            if !free.is_empty() {
                *cat = i;
                return Some(*rng.pick(&free));
            }
        }
        // every sentence was used: start again
        used.clear();
    }
    None
}

/// The text of one clip: sentences of the corpus joined by ` = `, following the course of a QSO
/// (opening, exchange, topics, closing words once three quarters of the target are keyed), no
/// sentence twice while the corpus lasts, until the real keying time (`fist`, the stream of
/// `scenario_seed`) reaches `target_s`. A sentence that ends the over (`<SK>`, `<KN>`) is taken
/// only as the last one, when it brings the keying time to the target. `fist` is reduced as
/// [`limit_gaps`] says. Returns the sentences with their slots filled and the slot values.
fn long_text(
    target_s: f64,
    fist: &mut Fist,
    scenario_seed: u64,
    rng: &mut Rng,
) -> Option<(String, crate::ragchew_open::SlotValues)> {
    let c = corpus();
    let slots = draw_slots(rng)?;
    let mut cat = first_category(c, rng);
    let mut text = String::new();
    let mut used: Vec<&'static str> = Vec::new();
    let mut seconds = 0.0;
    // far more than any clip needs (the shortest sentence at 35 WPM takes about a second)
    for _ in 0..4000 {
        if seconds >= target_s {
            return Some((text, slots));
        }
        let closing_phase = seconds >= CLOSING_SHARE * target_s;
        let mut rejected: Vec<&'static str> = Vec::new();
        let (template, joined) = loop {
            let t = pick_template(c, &mut cat, closing_phase, &mut used, &rejected, rng)?;
            let sentence = fill(t, &slots);
            let joined = if text.is_empty() {
                sentence
            } else {
                format!("{text} = {sentence}")
            };
            let (d, _) = keying_stats(&joined, fist, scenario_seed);
            // too short an end of the over, or too long a sentence (only while others are left)
            if (ends_over(t) && d < target_s)
                || (d > target_s + OVERSHOOT_S && rejected.len() < MAX_REJECTS)
            {
                rejected.push(t);
                continue;
            }
            break (t, joined);
        };
        used.push(template);
        text = joined;
        seconds = limit_gaps(&text, fist, scenario_seed);
        cat = long_next_category(c, cat, seconds >= CLOSING_SHARE * target_s, rng);
    }
    None
}

/// A clip of the suite. `hand` selects the half (hand fist or machine keying), `snr_idx` the index
/// in `BENCH_SNRS` (use [`LONG_SNR_IDX`]), `wpm_idx` the index in [`LONG_WPMS`] (out of range is
/// clamped), `clip` the clip in its cell. `is_known` names callsigns the text must not contain
/// (replaced after the sentences are chosen, as in `ragchew-open-v1-draft`; a replacement may
/// change the length of the text by a character or two, so the keying time is that of the replaced
/// text and the word gap is limited once more on it). `None` only if no unknown callsign can be
/// found.
pub fn long_scenario(
    hand: bool,
    snr_idx: usize,
    wpm_idx: usize,
    clip: u32,
    is_known: &dyn Fn(&str) -> bool,
) -> Option<(Scenario, TrafficText)> {
    let wpm_idx = wpm_idx.min(LONG_WPMS.len() - 1);
    let wpm = LONG_WPMS[wpm_idx];
    let base = if hand {
        LONG_SEED_HAND
    } else {
        LONG_SEED_MACHINE
    };
    let mut sc = seeded_scenario(base, BenchCond::Awgn, snr_idx, wpm_idx, clip);
    let root = Rng::from_seed(mix(sc.seed ^ 0x4C4F_4E47_5241_4743));
    let mut rng = root.fork(905);
    let target_s = root.fork(907).range(LONG_MIN_S, LONG_MAX_S);
    let mut fist = if hand {
        let mut r = root.fork(906);
        let kind = if r.bool(0.5) {
            FistKind::Bug
        } else {
            FistKind::Straight
        };
        sample_fist(kind, wpm, &mut r)
    } else {
        Fist::machine(wpm)
    };
    let (text, slots) = long_text(target_s, &mut fist, sc.seed, &mut rng)?;
    let text = finish_text(text, slots, &[], &rng, is_known)?;
    // the replaced callsigns may have other lengths: keep the longest gap in bounds on the final text
    limit_gaps(&text.text, &mut fist, sc.seed);
    sc.primary.fist = fist;
    sc.primary.text = text.text.clone();
    sc.callsigns = text.callsigns.clone();
    Some((sc, text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::BENCH_SNRS;
    use crate::ragchew_open::OPEN_WPMS;
    use crate::render::render;
    use std::collections::BTreeSet;

    fn none(_: &str) -> bool {
        false
    }

    /// The longest gap between two marks and the keying time (first to last mark) of a clip's labels.
    fn gap_and_time(sc: &Scenario) -> (f64, f64) {
        let (_, labels) = render(sc);
        let gap = labels
            .marks
            .windows(2)
            .map(|w| w[1].t_on - w[0].t_off)
            .fold(0.0, f64::max);
        let (first, last) = (labels.chars.first(), labels.chars.last());
        let time = match (first, last) {
            (Some(f), Some(l)) => l.t_end - f.t_start,
            _ => 0.0,
        };
        (gap, time)
    }

    #[test]
    fn grid_is_the_one_of_the_task() {
        let snrs: Vec<f64> = LONG_SNR_IDX.iter().map(|&i| BENCH_SNRS[i]).collect();
        assert_eq!(snrs, [-9.0, -3.0, 3.0, 10.0]);
        assert_eq!(LONG_WPMS, OPEN_WPMS);
        // own seeds: none of the other suites' bases
        for other in [
            crate::ragchew_open::OPEN_SEED_MACHINE,
            crate::ragchew_open::OPEN_SEED_HAND,
            crate::bench::BENCH_SEED,
            crate::bench::OOV_SEED,
            crate::bench::VAL_SEED,
            crate::bench::PROFILE_SEED,
        ] {
            assert!(other != LONG_SEED_MACHINE && other != LONG_SEED_HAND);
        }
        assert_ne!(LONG_SEED_MACHINE, LONG_SEED_HAND);
    }

    #[test]
    fn same_clip_same_scenario_and_other_clip_other_text() {
        for hand in [false, true] {
            let a = long_scenario(hand, 3, 1, 1, &none).unwrap();
            let b = long_scenario(hand, 3, 1, 1, &none).unwrap();
            assert_eq!(a.0, b.0);
            assert_eq!(a.1, b.1);
            let texts: BTreeSet<String> = (0..12)
                .map(|clip| long_scenario(hand, 3, 1, clip, &none).unwrap().1.text)
                .collect();
            assert_eq!(texts.len(), 12, "every clip index gives its own text");
        }
        let m = long_scenario(false, 3, 1, 0, &none).unwrap().0;
        let h = long_scenario(true, 3, 1, 0, &none).unwrap().0;
        assert_eq!(m.primary.fist.kind, FistKind::Machine);
        assert!(matches!(
            h.primary.fist.kind,
            FistKind::Bug | FistKind::Straight
        ));
        assert_ne!(m.primary.text, h.primary.text);
    }

    #[test]
    fn every_cell_keys_between_110_and_260_seconds_without_a_long_gap() {
        // the whole grid, clips 0..2, rendered: the labels are what the decoder is measured against
        for hand in [false, true] {
            for &si in &LONG_SNR_IDX {
                for wi in 0..LONG_WPMS.len() {
                    for clip in 0..3 {
                        let (sc, t) = long_scenario(hand, si, wi, clip, &none).unwrap();
                        assert!(!t.text.contains('{'));
                        assert!(cw_core::token::encode(&t.text).is_ok(), "{}", t.text);
                        let (gap, time) = gap_and_time(&sc);
                        assert!(
                            gap < LONG_GAP_LIMIT_S,
                            "hand {hand} snr {si} wpm {wi} clip {clip}: gap {gap}"
                        );
                        assert!(
                            (110.0..=260.0).contains(&time),
                            "hand {hand} snr {si} wpm {wi} clip {clip}: {time} s"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_slowest_hand_cells_keep_their_gaps_on_many_clips() {
        // the keying `render` gives (same stream), without the audio: 16 and 22 WPM, the hand half, 4 x 40 clips
        let mut worst = 0.0f64;
        for &si in &LONG_SNR_IDX {
            for wi in 0..2 {
                for clip in 0..40 {
                    let (sc, _) = long_scenario(true, si, wi, clip, &none).unwrap();
                    let (_, gap) = keying_stats(&sc.primary.text, &sc.primary.fist, sc.seed);
                    worst = worst.max(gap);
                }
            }
        }
        assert!(worst < LONG_GAP_LIMIT_S, "longest gap {worst} s");
    }

    #[test]
    fn keying_times_follow_the_target_and_cover_the_range() {
        let mut times = Vec::new();
        for clip in 0..40 {
            let (sc, _) =
                long_scenario(clip % 2 == 0, 3, (clip % 4) as usize, clip, &none).unwrap();
            let (time, _) = keying_stats(&sc.primary.text, &sc.primary.fist, sc.seed);
            times.push(time);
        }
        assert!(
            times.iter().all(|t| (110.0..=260.0).contains(t)),
            "{times:?}"
        );
        let short = times.iter().filter(|&&t| t < 150.0).count();
        let long = times.iter().filter(|&&t| t > 210.0).count();
        assert!(
            short >= 3 && long >= 3,
            "{short} short, {long} long: {times:?}"
        );
    }

    #[test]
    fn sentences_are_not_repeated_in_a_clip() {
        for clip in 0..20 {
            let (_, t) = long_scenario(clip % 2 == 0, 5, 3, clip, &none).unwrap();
            let parts: Vec<&str> = t.text.split(" = ").collect();
            assert!(parts.len() > 10, "{} sentences", parts.len());
            // a sentence is not used twice; a few phrases (`{call} DE {mycall}`, `CUL`) belong to several
            // sentences, so only a few phrases may repeat
            let distinct: BTreeSet<&str> = parts.iter().copied().collect();
            assert!(
                distinct.len() + 3 >= parts.len(),
                "phrases repeat: {}",
                t.text
            );
        }
    }

    #[test]
    fn the_over_follows_a_qso_and_closes_only_at_the_end() {
        let c = corpus();
        let closing: BTreeSet<String> = c
            .categories
            .iter()
            .filter(|x| x.0 == CLOSING)
            .flat_map(|x| x.1.iter())
            .flat_map(|t| t.split(" = "))
            .filter(|p| !p.contains('{'))
            .map(str::to_string)
            .collect();
        let mut closes_late = 0;
        let mut total = 0;
        for clip in 0..20 {
            let (_, t) = long_scenario(false, 5, 1, clip, &none).unwrap();
            let parts: Vec<&str> = t.text.split(" = ").collect();
            let early = &parts[..parts.len() / 2];
            // the first half holds no closing-only phrase (a phrase the other categories lack)
            assert!(
                early.iter().all(|p| !closing.contains(*p)
                    || c.categories
                        .iter()
                        .any(|x| x.0 != CLOSING && x.1.iter().any(|tt| tt.contains(*p)))),
                "closing words in the first half: {}",
                t.text
            );
            total += 1;
            if parts[parts.len() / 2..]
                .iter()
                .any(|p| closing.contains(*p))
            {
                closes_late += 1;
            }
        }
        assert!(closes_late * 2 >= total, "{closes_late}/{total} close late");
    }

    #[test]
    fn known_callsigns_are_replaced_and_the_sentences_stay() {
        let mut replaced = 0;
        for clip in 0..60u32 {
            let hand = clip % 2 == 0;
            let (plain, t) = long_scenario(hand, 3, 2, clip, &none).unwrap();
            let Some(first) = t.callsigns.first().cloned() else {
                continue;
            };
            let is_known = |c: &str| c == first;
            let (_, t2) = long_scenario(hand, 3, 2, clip, &is_known).unwrap();
            assert!(!t2.callsigns.contains(&first));
            let (new_w, old_w): (Vec<&str>, Vec<&str>) =
                (t2.text.split(' ').collect(), t.text.split(' ').collect());
            assert_eq!(new_w.len(), old_w.len());
            for (n, o) in new_w.iter().zip(&old_w) {
                assert!(n == o || *o == first, "{n} / {o}");
            }
            assert_ne!(plain.primary.text, t2.text);
            replaced += 1;
        }
        assert!(replaced >= 5, "{replaced} clips with a callsign");
    }

    #[test]
    fn a_long_word_gap_is_reduced_and_nothing_else() {
        // a bug at 16 WPM with the longest word gap and a heavy gap jitter reaches 1.5 s
        let mut f = Fist {
            kind: FistKind::Bug,
            word_gap: 14.0,
            jitter_gap: 0.3,
            ..Fist::machine(16.0)
        };
        let text = (0..60).map(|_| "AB").collect::<Vec<_>>().join(" ");
        let (_, before) = keying_stats(&text, &f, 7);
        assert!(before > GAP_TARGET_S, "{before}");
        let reduced = f.clone();
        let mut f2 = reduced.clone();
        limit_gaps(&text, &mut f2, 7);
        let (_, after) = keying_stats(&text, &f2, 7);
        assert!(after <= GAP_TARGET_S + 1e-9, "{after}");
        assert!(f2.word_gap < reduced.word_gap && f2.word_gap >= f2.char_gap);
        assert_eq!(
            Fist {
                word_gap: reduced.word_gap,
                ..f2.clone()
            },
            reduced
        );
        // a fist that is already in bounds is left alone
        f.word_gap = 7.0;
        f.jitter_gap = 0.0;
        let mut g = f.clone();
        limit_gaps(&text, &mut g, 7);
        assert_eq!(g, f);
    }
}
