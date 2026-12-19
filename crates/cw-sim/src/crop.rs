//! Clips that start in the middle of a transmission (training distribution `train-v2`).
//!
//! A real receiver is often switched on, or a channel opened, while a station is already sending.
//! `render` always begins with a noise-only lead-in, so models trained on it never see that. A crop
//! drops the first seconds of the audio; characters that began before the cut get no label.

use crate::dist::ScenarioDist;
use crate::keying::{CharSpan, Mark};
use crate::scenario::Labels;
use cw_core::rng::{mix, Rng};
use cw_core::token::{decode, SPACE};

/// Sample rate of rendered audio.
const FS: f64 = 8000.0;
/// At least this long a stretch of keyed text is kept after the cut.
const KEEP_S: f64 = 1.0;
/// Stream-separation constant for the crop draws (keeps `sample_scenario` draws untouched).
const CROP_TAG: u64 = 0xC20B_57A7;

/// Seconds to cut from the start of the clip for example `seed`, or `0.0` for no crop.
///
/// Uses its own generator, so the scenario draws (and every existing preset, which has
/// `p_crop_start = 0`) are unchanged. At least the last character is always kept.
pub fn sample_crop(dist: &ScenarioDist, labels: &Labels, seed: u64) -> f64 {
    let mut rng = Rng::from_seed(mix(seed ^ CROP_TAG));
    if !rng.bool(dist.p_crop_start) {
        return 0.0;
    }
    let Some(last) = labels.chars.last() else {
        return 0.0;
    };
    let (lo, hi) = dist.crop_start_s;
    let hi = hi.min(last.t_start - KEEP_S);
    if hi.is_nan() || lo.is_nan() || hi <= lo || lo < 0.0 {
        return 0.0;
    }
    let cut = rng.range(lo, hi);
    if dist.crop_on_gap {
        cut_in_gap(labels, cut, hi)
    } else {
        cut
    }
}

/// `true` when a cut at `cut` goes through a character (after it began, before it ended): what is
/// left of that character has audio and no label.
pub fn cuts_a_character(labels: &Labels, cut: f64) -> bool {
    labels
        .chars
        .iter()
        .any(|c| c.t_start < cut && cut < c.t_end)
}

/// Moves a cut that goes through a character to the middle of the nearest gap between characters
/// (the one before the character, or the one after it when that is not later than `limit`). A cut
/// that is already in a gap, or has no gap to go to, stays.
fn cut_in_gap(labels: &Labels, cut: f64, limit: f64) -> f64 {
    let Some(i) = labels
        .chars
        .iter()
        .position(|c| c.t_start < cut && cut < c.t_end)
    else {
        return cut;
    };
    let c = &labels.chars[i];
    let before = i
        .checked_sub(1)
        .map(|j| (labels.chars[j].t_end + c.t_start) / 2.0);
    let after = labels
        .chars
        .get(i + 1)
        .map(|n| (c.t_end + n.t_start) / 2.0)
        .filter(|t| *t <= limit);
    match (before, after) {
        (Some(b), Some(a)) => {
            if cut - b <= a - cut {
                b
            } else {
                a
            }
        }
        (Some(b), None) => b,
        (None, Some(a)) => a,
        // the first character: the whole clip before it is a gap
        (None, None) => 0.0,
    }
}

/// Drop the first `crop_s` seconds of `audio` and shift `labels` accordingly.
///
/// Characters whose first mark starts before the cut are removed from `chars` and `tokens` (the
/// leading word spaces too); marks before the cut are removed or clipped at 0. `crop_s <= 0` or a
/// non-finite value changes nothing. Cutting more than the clip holds leaves an empty clip.
pub fn crop_start(audio: &mut Vec<f32>, labels: &mut Labels, crop_s: f64) {
    if !(crop_s.is_finite() && crop_s > 0.0) {
        return;
    }
    let n = ((crop_s * FS).round() as usize).min(audio.len());
    audio.drain(..n);
    let cut = n as f64 / FS;
    // characters that started before the cut are gone; `chars` has one entry per non-space token
    let dropped = labels.chars.iter().filter(|c| c.t_start < cut).count();
    let mut seen = 0;
    let first_kept = labels
        .tokens
        .iter()
        .position(|&t| {
            if t == SPACE {
                return false;
            }
            seen += 1;
            seen > dropped
        })
        .unwrap_or(labels.tokens.len());
    labels.tokens.drain(..first_kept);
    labels.text = decode(&labels.tokens);
    labels.chars = labels
        .chars
        .iter()
        .filter(|c| c.t_start >= cut)
        .map(|c| CharSpan {
            token: c.token,
            t_start: c.t_start - cut,
            t_end: c.t_end - cut,
        })
        .collect();
    labels.marks = labels
        .marks
        .iter()
        .filter(|m| m.t_off > cut)
        .map(|m| Mark {
            t_on: (m.t_on - cut).max(0.0),
            t_off: m.t_off - cut,
        })
        .collect();
    labels.duration_s = (labels.duration_s - cut).max(0.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dist::{sample_scenario, ScenarioDist};
    use crate::render::{key_mask, render};

    fn clip(seed: u64) -> (Vec<f32>, Labels) {
        render(&sample_scenario(&ScenarioDist::train_v1(), seed))
    }

    #[test]
    fn crop_shifts_audio_and_labels_consistently() {
        for seed in 0..40 {
            let (audio, labels) = clip(seed);
            let Some(last) = labels.chars.last() else {
                continue;
            };
            let cut = (last.t_start * 0.5).max(0.3);
            let (mut a, mut l) = (audio.clone(), labels.clone());
            crop_start(&mut a, &mut l, cut);
            let n = (cut * 8000.0).round() as usize;
            assert_eq!(a.len(), audio.len() - n);
            assert_eq!(&a[..], &audio[n..]);
            assert!((l.duration_s - (labels.duration_s - n as f64 / 8000.0)).abs() < 1e-9);
            assert!(l
                .chars
                .iter()
                .all(|c| c.t_start >= 0.0 && c.t_end > c.t_start));
            assert!(l.marks.iter().all(|m| m.t_on >= 0.0 && m.t_off > m.t_on));
            // one kept character per non-space token, in order, text follows tokens
            assert_eq!(
                l.chars.len(),
                l.tokens.iter().filter(|&&t| t != SPACE).count()
            );
            assert_eq!(
                l.chars.iter().map(|c| c.token).collect::<Vec<_>>(),
                l.tokens
                    .iter()
                    .copied()
                    .filter(|&t| t != SPACE)
                    .collect::<Vec<_>>()
            );
            assert_eq!(l.text, decode(&l.tokens));
            assert!(l.tokens.first().is_none_or(|&t| t != SPACE));
            // the key mask is still the right length and starts consistent with the marks
            let km = key_mask(&l, 200);
            assert_eq!(km.len(), 200);
        }
    }

    #[test]
    fn crop_zero_negative_and_nan_change_nothing() {
        let (audio, labels) = clip(3);
        for c in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let (mut a, mut l) = (audio.clone(), labels.clone());
            crop_start(&mut a, &mut l, c);
            assert_eq!(a, audio);
            assert_eq!(l.tokens, labels.tokens);
            assert_eq!(l.marks, labels.marks);
        }
    }

    #[test]
    fn cutting_everything_leaves_an_empty_clip_without_panicking() {
        let (mut a, mut l) = clip(5);
        crop_start(&mut a, &mut l, 1.0e6);
        assert!(a.is_empty() && l.tokens.is_empty() && l.chars.is_empty() && l.marks.is_empty());
        assert_eq!(l.duration_s, 0.0);
    }

    #[test]
    fn existing_presets_never_crop_and_train_v2_crops_about_a_third() {
        let (_, labels) = clip(1);
        for name in ["train-v1", "train-easy"] {
            let d = ScenarioDist::preset(name).unwrap();
            assert!((0..200).all(|s| sample_crop(&d, &labels, s) == 0.0));
        }
        let d = ScenarioDist::preset("train-v2").unwrap();
        let (mut crops, mut total) = (0, 0);
        for seed in 0..400 {
            let (_, l) = clip(seed);
            if l.chars.len() < 3 {
                continue;
            }
            total += 1;
            let c = sample_crop(&d, &l, seed);
            assert_eq!(c, sample_crop(&d, &l, seed), "deterministic");
            if c > 0.0 {
                crops += 1;
                let last = l.chars.last().unwrap();
                assert!(
                    c <= d.crop_start_s.1 && c < last.t_start,
                    "last character kept"
                );
            }
        }
        let share = crops as f64 / total as f64;
        assert!((0.15..0.5).contains(&share), "share {share}");
    }

    #[test]
    fn a_crop_on_the_gap_never_cuts_through_a_character_and_the_old_crop_does() {
        let old = ScenarioDist::train_v2();
        let new = ScenarioDist {
            crop_on_gap: true,
            ..ScenarioDist::train_v2()
        };
        let (mut cropped, mut old_cuts, mut new_cuts, mut moved) = (0, 0, 0, 0);
        for seed in 0..600 {
            let (_, labels) = render(&sample_scenario(&old, seed));
            let a = sample_crop(&old, &labels, seed);
            let b = sample_crop(&new, &labels, seed);
            if a == 0.0 {
                assert_eq!(b, 0.0, "no crop stays no crop");
                continue;
            }
            cropped += 1;
            old_cuts += usize::from(cuts_a_character(&labels, a));
            new_cuts += usize::from(cuts_a_character(&labels, b));
            moved += usize::from((a - b).abs() > 1e-12);
            // at least the last character is still kept
            let last = labels.chars.last().unwrap();
            assert!(b <= last.t_start, "seed {seed}");
        }
        eprintln!("MEASURE crop: {cropped} crops, {old_cuts} cut a character before, {new_cuts} after, {moved} moved");
        assert!(cropped > 100, "{cropped}");
        // before: a visible share of the crops cuts through a character; after: none
        assert!(
            old_cuts as f64 / cropped as f64 > 0.05,
            "{old_cuts}/{cropped}"
        );
        assert_eq!(new_cuts, 0);
        assert_eq!(moved, old_cuts, "only the crops that cut a character move");
    }
}
