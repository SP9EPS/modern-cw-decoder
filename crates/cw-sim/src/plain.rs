//! Plain English text from a fixed word list (T11.1 `stress-v1`, T11.3 `train-v3`).

use crate::textgen::Message;
use cw_core::rng::Rng;

/// The plain English words (one per line of `plain_words.txt`; `#` lines are comments).
pub fn plain_words() -> Vec<&'static str> {
    include_str!("plain_words.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

/// The training words of the presets from `train-v5` on (`train_plain_words.txt`): disjoint from
/// [`plain_words`], so that no test word of `stress-v1` is a training word.
pub fn train_plain_words() -> Vec<&'static str> {
    include_str!("train_plain_words.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

/// Uniformly drawn words joined by single spaces, growing until `dur(text)` reaches `min_s` and
/// never exceeding `max_s` (the first word may). `dur` is the keying time of a text; it carries
/// the speed and the gaps, so the caller decides how a clip is timed. The text has no callsigns.
pub fn gen_plain_text(dur: &dyn Fn(&str) -> f64, min_s: f64, max_s: f64, rng: &mut Rng) -> Message {
    gen_plain_text_from(&plain_words(), dur, min_s, max_s, rng)
}

/// [`gen_plain_text`] with another list of words.
pub fn gen_plain_text_from(
    words: &[&str],
    dur: &dyn Fn(&str) -> f64,
    min_s: f64,
    max_s: f64,
    rng: &mut Rng,
) -> Message {
    let mut text = String::new();
    while dur(&text) < min_s && !words.is_empty() {
        let w = words[rng.int_range(0, words.len() as i64) as usize];
        let next = if text.is_empty() {
            w.to_string()
        } else {
            format!("{text} {w}")
        };
        if dur(&next) > max_s && !text.is_empty() {
            break;
        }
        text = next;
    }
    Message {
        text,
        callsigns: Vec::new(),
    }
}

/// Probability that one step of [`gen_plain_text_v10`] appends a pair of short words from
/// [`SHORT_PAIRS`] (two words at once).
pub const V10_P_PAIR: f64 = 0.08;
/// Probability that one step that is not a pair appends a single short word (the rest are long
/// words); with [`V10_P_PAIR`] this gives about 47 % short words among the words of a text.
pub const V10_P_SHORT: f64 = 0.38;

/// Pairs of consecutive short words that ordinary text has often (`I AM`, `IT IS`, `TO A` ...), so
/// that a short word followed by another short word is seen in training. Every word is in
/// `train_short_words.txt` (a test checks it).
pub const SHORT_PAIRS: [&str; 30] = [
    "I AM", "IT IS", "TO A", "OF A", "IN THE", "ON A", "I DO", "WE ARE", "U ARE", "IS A", "AS A",
    "I CAN", "IT WAS", "TO BE", "TO THE", "AT THE", "I GO", "WE DO", "IS IT", "DO U", "AM I",
    "SO I", "AS WE", "BY THE", "TO US", "OF MY", "IN MY", "ON MY", "IF U", "IF I",
];

/// Probability that a plain-text clip of `train-v10-draft` opens with one of the one-letter words
/// `I`, `A`, `U` followed by a varied next word (T47.13): the first probe showed that the space
/// after such a word is not learned when it is the first word of a clip, which the earlier text
/// (a one-letter word first in about 1.6 % of the clips) hardly ever showed.
pub const V10_P_OPEN: f64 = 0.35;

/// The opening words of [`V10_P_OPEN`] with their weights (5:3:2).
pub const OPEN_LETTERS: [(f64, &str); 3] = [(5.0, "I"), (3.0, "A"), (2.0, "U")];

/// Words that follow an opening `I`: verbs and auxiliaries (weights favour `AM`, `HAVE`).
pub const OPEN_AFTER_I: [(f64, &str); 32] = [
    (4.0, "AM"),
    (3.0, "HAVE"),
    (2.0, "WILL"),
    (2.0, "WAS"),
    (2.0, "CAN"),
    (1.0, "HOPE"),
    (1.0, "LIKE"),
    (1.0, "USE"),
    (1.0, "RUN"),
    (1.0, "LIVE"),
    (1.0, "WORK"),
    (1.0, "NEED"),
    (1.0, "GOT"),
    (1.0, "HEAR"),
    (1.0, "THINK"),
    (1.0, "KNOW"),
    (1.0, "MUST"),
    (1.0, "DO"),
    (1.0, "SEE"),
    (1.0, "WENT"),
    (1.0, "HAD"),
    (1.0, "FEEL"),
    (1.0, "CALL"),
    (1.0, "COPY"),
    (1.0, "WISH"),
    (1.0, "GO"),
    (1.0, "SAW"),
    (1.0, "WANT"),
    (1.0, "TRY"),
    (1.0, "SEND"),
    (1.0, "LOVE"),
    (1.0, "MISS"),
];

/// Words that follow an opening `A` besides a long word of the training list (nouns, adjectives).
pub const OPEN_AFTER_A: [(f64, &str); 14] = [
    (2.0, "NICE"),
    (2.0, "GOOD"),
    (2.0, "NEW"),
    (1.0, "BIG"),
    (1.0, "FEW"),
    (2.0, "LOT"),
    (2.0, "BIT"),
    (1.0, "LONG"),
    (1.0, "COLD"),
    (1.0, "SMALL"),
    (1.0, "GREAT"),
    (1.0, "QUIET"),
    (1.0, "FRIEND"),
    (1.0, "DAY"),
];

/// Words that follow an opening `U`.
pub const OPEN_AFTER_U: [(f64, &str); 14] = [
    (3.0, "ARE"),
    (2.0, "HAVE"),
    (2.0, "CAN"),
    (2.0, "WILL"),
    (2.0, "DO"),
    (1.0, "GOT"),
    (1.0, "MUST"),
    (1.0, "SEE"),
    (1.0, "KNOW"),
    (1.0, "NEED"),
    (1.0, "WANT"),
    (1.0, "SOUND"),
    (1.0, "LOOK"),
    (1.0, "WERE"),
];

/// The two-word opening of a plain text of `train-v10-draft`: `I`, `A` or `U` (weights
/// [`OPEN_LETTERS`]) and a next word that depends on the letter (for `A` half the time a long word
/// of `long`, else a word of [`OPEN_AFTER_A`]). `long` must not be empty.
pub fn plain_opening(long: &[&str], rng: &mut Rng) -> String {
    let first = *rng.pick_weighted(&OPEN_LETTERS);
    let next = match first {
        "I" => *rng.pick_weighted(&OPEN_AFTER_I),
        "A" if rng.bool(0.5) => long[rng.int_range(0, long.len() as i64) as usize],
        "A" => *rng.pick_weighted(&OPEN_AFTER_A),
        _ => *rng.pick_weighted(&OPEN_AFTER_U),
    };
    format!("{first} {next}")
}

/// The short words of `train_short_words.txt` with their weights (`WORD weight` per line; `#`
/// lines are comments; a line that does not parse is skipped, a test checks that none is).
pub fn short_words() -> Vec<(f64, &'static str)> {
    include_str!("train_short_words.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let (w, n) = l.split_once(' ')?;
            let n: f64 = n.trim().parse().ok()?;
            (n > 0.0).then_some((n, w))
        })
        .collect()
}

/// Plain text of `train-v10-draft` (T47.9): like [`gen_plain_text_from`], but each step appends a
/// pair of short words ([`SHORT_PAIRS`], probability [`V10_P_PAIR`]), a short word drawn by weight
/// from `short` (probability [`V10_P_SHORT`] of the rest) or a uniformly drawn long word. Short words
/// therefore occur at the start, in the middle and at the end of a text, single (`A`, `I`, `U`) and in
/// pairs. With probability [`V10_P_OPEN`] the text starts with [`plain_opening`] (`I AM`, `A NICE`,
/// `U ARE` ...). The text grows until `dur(text)` reaches `min_s` and never exceeds `max_s` (the first step
/// may). No callsigns.
pub fn gen_plain_text_v10(
    long: &[&str],
    short: &[(f64, &str)],
    dur: &dyn Fn(&str) -> f64,
    min_s: f64,
    max_s: f64,
    rng: &mut Rng,
) -> Message {
    gen_plain_text_v10_with(long, short, V10_P_SHORT, dur, min_s, max_s, rng)
}

/// [`gen_plain_text_v10`] with the probability of a single short word `p_short` given instead of
/// [`V10_P_SHORT`] (the parameter `short=` of a preset spec, T47.19). The draws are the same ones
/// with another threshold, so `p_short == V10_P_SHORT` gives the text of [`gen_plain_text_v10`].
pub fn gen_plain_text_v10_with(
    long: &[&str],
    short: &[(f64, &str)],
    p_short: f64,
    dur: &dyn Fn(&str) -> f64,
    min_s: f64,
    max_s: f64,
    rng: &mut Rng,
) -> Message {
    let mut text = String::new();
    if !long.is_empty() && !short.is_empty() && dur(&text) < min_s && rng.bool(V10_P_OPEN) {
        text = plain_opening(long, rng);
    }
    while dur(&text) < min_s && !long.is_empty() && !short.is_empty() {
        let step: String = if rng.bool(V10_P_PAIR) {
            SHORT_PAIRS[rng.int_range(0, SHORT_PAIRS.len() as i64) as usize].to_string()
        } else if rng.bool(p_short) {
            rng.pick_weighted(short).to_string()
        } else {
            long[rng.int_range(0, long.len() as i64) as usize].to_string()
        };
        let next = if text.is_empty() {
            step
        } else {
            format!("{text} {step}")
        };
        if dur(&next) > max_s && !text.is_empty() {
            break;
        }
        text = next;
    }
    Message {
        text,
        callsigns: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::textgen::nominal_duration_s;
    use std::collections::HashSet;

    #[test]
    fn words_are_the_frozen_list() {
        let w = plain_words();
        assert_eq!(w.len(), 474);
        assert_eq!(w.iter().collect::<HashSet<_>>().len(), 474);
        assert_eq!((w[0], w[w.len() - 1]), ("AN", "PRESIDENT"));
    }

    #[test]
    fn plain_lists_are_disjoint_and_the_training_words_can_be_keyed() {
        let test: HashSet<&str> = plain_words().into_iter().collect();
        let train = train_plain_words();
        assert!(train.len() >= 300, "{}", train.len());
        assert_eq!(train.iter().collect::<HashSet<_>>().len(), train.len());
        for w in &train {
            assert!(!test.contains(w), "{w} is a test word");
            assert!(
                w.chars().all(|c| c.is_ascii_uppercase()) && cw_core::token::encode(w).is_ok(),
                "{w}"
            );
        }
    }

    #[test]
    fn text_reaches_the_minimum_and_respects_the_maximum() {
        let words: HashSet<&str> = plain_words().into_iter().collect();
        for seed in 0..50 {
            let mut rng = Rng::from_seed(seed);
            let dur = |t: &str| nominal_duration_s(t, 25.0);
            let m = gen_plain_text(&dur, 8.0, 12.0, &mut rng);
            let d = nominal_duration_s(&m.text, 25.0);
            assert!((8.0..=12.0).contains(&d), "seed {seed}: {d}");
            assert!(m.callsigns.is_empty());
            assert!(m.text.split(' ').all(|w| words.contains(w)), "seed {seed}");
        }
    }

    #[test]
    fn same_seed_same_text() {
        let dur = |t: &str| nominal_duration_s(t, 20.0);
        let a = gen_plain_text(&dur, 5.0, 8.0, &mut Rng::from_seed(3));
        let b = gen_plain_text(&dur, 5.0, 8.0, &mut Rng::from_seed(3));
        assert_eq!(a, b);
    }

    #[test]
    fn short_words_parse_completely_and_have_the_required_words() {
        let lines = include_str!("train_short_words.txt")
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .count();
        let s = short_words();
        assert_eq!(s.len(), lines, "a line did not parse");
        let set: HashSet<&str> = s.iter().map(|x| x.1).collect();
        assert_eq!(set.len(), s.len(), "duplicate word");
        for w in &s {
            assert!((1..=3).contains(&w.1.len()), "{}", w.1);
            assert!(cw_core::token::encode(w.1).is_ok(), "{}", w.1);
        }
        let required = "A I U AM WE IT DO IS MY TO IN ON AT OF OR IF SO NO UP ME HE BE AN AS BY GO THE AND FOR \
            YOU ARE NOT BUT HAS HAD WAS CAN NOW HOW TOO R K N ES UR HR HW FB OM GM GA GE GN TU 73 RST RIG \
            ANT WX PSE TNX AGN CUL VY";
        for w in required.split(' ') {
            assert!(set.contains(w), "missing {w}");
        }
        let weight = |w: &str| s.iter().find(|x| x.1 == w).map_or(0.0, |x| x.0);
        assert!(
            weight("A") > weight("AM")
                && weight("THE") > weight("HAS")
                && weight("TO") > weight("OR")
        );
    }

    #[test]
    fn short_words_are_not_in_the_long_training_list() {
        let long: HashSet<&str> = train_plain_words().into_iter().collect();
        for (_, w) in short_words() {
            assert!(!long.contains(w), "{w} is in train_plain_words.txt");
        }
    }

    #[test]
    fn short_pairs_use_listed_short_words() {
        let set: HashSet<&str> = short_words().iter().map(|x| x.1).collect();
        for p in SHORT_PAIRS {
            let w: Vec<&str> = p.split(' ').collect();
            assert_eq!(w.len(), 2, "{p}");
            assert!(w.iter().all(|x| set.contains(x)), "{p}");
        }
    }

    #[test]
    fn v10_text_mixes_short_and_long_words_within_the_limits() {
        let long = train_plain_words();
        let short = short_words();
        let short_set: HashSet<&str> = short.iter().map(|x| x.1).collect();
        let opening: HashSet<&str> = OPEN_AFTER_I
            .iter()
            .chain(&OPEN_AFTER_A)
            .chain(&OPEN_AFTER_U)
            .map(|x| x.1)
            .collect();
        let (mut n, mut n_short, mut first, mut last, mut mid, mut pairs, mut singles) =
            (0usize, 0usize, 0, 0, 0, 0, 0);
        for seed in 0..400 {
            let mut rng = Rng::from_seed(seed);
            let dur = |t: &str| nominal_duration_s(t, 25.0);
            let m = gen_plain_text_v10(&long, &short, &dur, 8.0, 12.0, &mut rng);
            let d = nominal_duration_s(&m.text, 25.0);
            assert!((8.0..=12.0).contains(&d), "seed {seed}: {d}");
            assert!(m.callsigns.is_empty());
            let w: Vec<&str> = m.text.split(' ').collect();
            for (i, x) in w.iter().enumerate() {
                let is_short = short_set.contains(x);
                assert!(is_short || long.contains(x) || opening.contains(x), "{x}");
                n += 1;
                n_short += usize::from(is_short);
                if is_short {
                    if i == 0 {
                        first += 1;
                    } else if i + 1 == w.len() {
                        last += 1;
                    } else {
                        mid += 1;
                    }
                    if ["A", "I", "U"].contains(x) {
                        singles += 1;
                    }
                }
                if i > 0 && is_short && short_set.contains(w[i - 1]) {
                    pairs += 1;
                }
            }
        }
        let share = n_short as f64 / n as f64;
        assert!((0.40..=0.55).contains(&share), "short share {share}");
        assert!(first > 20 && last > 20 && mid > 200, "{first} {mid} {last}");
        assert!(pairs > 100 && singles > 100, "{pairs} {singles}");
    }

    #[test]
    fn opening_lists_are_valid_and_varied() {
        let long: HashSet<&str> = train_plain_words().into_iter().collect();
        assert!(OPEN_AFTER_I.len() >= 25 && OPEN_AFTER_A.len() >= 7 && OPEN_AFTER_U.len() >= 6);
        for list in [&OPEN_AFTER_I[..], &OPEN_AFTER_A[..], &OPEN_AFTER_U[..]] {
            let set: HashSet<&str> = list.iter().map(|x| x.1).collect();
            assert_eq!(set.len(), list.len(), "duplicate word");
            for (w, x) in list {
                assert!(*w > 0.0 && cw_core::token::encode(x).is_ok(), "{x}");
                assert!(
                    x.len() > 1 && x.chars().all(|c| c.is_ascii_uppercase()),
                    "{x}"
                );
            }
        }
        let wanted = "AM HAVE HOPE LIKE WILL WAS USE RUN LIVE WORK NEED GOT HEAR THINK KNOW MUST CAN DO SEE WENT HAD FEEL CALL COPY WISH";
        let set: HashSet<&str> = OPEN_AFTER_I.iter().map(|x| x.1).collect();
        for w in wanted.split(' ') {
            assert!(set.contains(w), "missing {w}");
        }
        let mut rng = Rng::from_seed(5);
        let mut seen_a_long = false;
        for _ in 0..500 {
            let o = plain_opening(&train_plain_words(), &mut rng);
            let (a, b) = o.split_once(' ').expect("two words");
            assert!(["I", "A", "U"].contains(&a), "{o}");
            assert!(b.len() > 1, "{o}");
            seen_a_long |= a == "A" && long.contains(b);
        }
        assert!(seen_a_long);
    }

    #[test]
    fn v10_text_opens_with_i_a_u_in_about_a_third_of_the_clips() {
        let (long, short) = (train_plain_words(), short_words());
        let (mut n, mut open, mut by) = (0usize, 0usize, [0usize; 3]);
        let mut after_i = HashSet::new();
        for seed in 0..3000 {
            let dur = |t: &str| nominal_duration_s(t, 25.0);
            let m = gen_plain_text_v10(&long, &short, &dur, 8.0, 12.0, &mut Rng::from_seed(seed));
            let w: Vec<&str> = m.text.split(' ').collect();
            n += 1;
            if let Some(i) = ["I", "A", "U"].iter().position(|x| *x == w[0]) {
                open += 1;
                by[i] += 1;
                if i == 0 {
                    after_i.insert(w[1].to_string());
                }
            }
        }
        // 0.35 of the clips by the opening, a little more by a first short word that is one of them
        let share = open as f64 / n as f64;
        assert!((0.33..=0.42).contains(&share), "{share}");
        assert!(by[0] > by[1] && by[1] > by[2] && by[2] > 100, "{by:?}");
        assert!(after_i.len() >= 25, "{}", after_i.len());
    }

    #[test]
    fn v10_text_is_deterministic() {
        let (long, short) = (train_plain_words(), short_words());
        let dur = |t: &str| nominal_duration_s(t, 20.0);
        let a = gen_plain_text_v10(&long, &short, &dur, 5.0, 8.0, &mut Rng::from_seed(3));
        let b = gen_plain_text_v10(&long, &short, &dur, 5.0, 8.0, &mut Rng::from_seed(3));
        assert_eq!(a, b);
        assert!(
            gen_plain_text_v10(&[], &short, &dur, 5.0, 8.0, &mut Rng::from_seed(3))
                .text
                .is_empty()
        );
    }
}
