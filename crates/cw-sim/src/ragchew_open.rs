//! The draft suite `ragchew-open-v1-draft` (T47.2): open-text conversation of a CW ragchew.
//!
//! `ragchew-v1` takes its words from a small table of the simulator (a handful of distinct
//! ordinary words), so it cannot say how readable the decoded words of a conversation are. This
//! suite draws its text from a corpus written separately (`ragchew_open_sentences.txt`, about
//! five hundred sentence templates in the style of a ragchew, with the usual CW abbreviations,
//! `=` between phrases and slots for callsigns, names, towns, reports and numbers). One clip is
//! one over: a few consecutive sentences that follow the course of a QSO (opening, exchange,
//! a topic or two, closing).
//!
//! Two halves, the same grid as `ragchew-v1` where it matters: AWGN conditions of
//! `synthetic-v1/awgn` at the nine SNRs of the benchmark, speeds 16, 22, 28 and 35 WPM, and the
//! keying either exactly as `ragchew-v1` (machine) or a hand fist of the existing `Hand` condition
//! of `synthetic-v1` (bug or straight key, 50 % each, `dist::sample_fist`). The suite is a draft:
//! it may change until a verdict depends on it, then it is frozen under a new name.

use crate::bench::{seeded_scenario, BenchCond};
use crate::dist::sample_fist;
use crate::keying::{Fist, FistKind};
use crate::profile_text::TrafficText;
use crate::scenario::Scenario;
use crate::textgen::gen_callsign;
use cw_core::rng::{mix, Rng};
use std::sync::OnceLock;

/// Name of the suite.
pub const OPEN_SUITE: &str = "ragchew-open-v1-draft";
/// Name of the suite with the lead-in phase rotated by clip (T47.17): the same clips as
/// [`OPEN_SUITE`], only the silence before the first mark differs (see [`open_lead_in_s`]).
pub const OPEN_SUITE_V1: &str = "ragchew-open-v1";
/// Base of the lead-in of the clips (s), the value of the draft.
pub const OPEN_LEAD_IN_BASE_S: f64 = 1.5;
/// Step of the lead-in rotation (s): one 4 ms phase of the 16 ms output frame.
pub const OPEN_LEAD_IN_STEP_S: f64 = 0.004;
/// Number of phases of the rotation.
pub const OPEN_LEAD_IN_PHASES: u32 = 4;
/// Seed base of the machine half (own family).
pub const OPEN_SEED_MACHINE: u64 = 20_261_212;
/// Seed base of the hand half (own family).
pub const OPEN_SEED_HAND: u64 = 20_261_213;
/// Speed grid in WPM (the conversational range).
pub const OPEN_WPMS: [f64; 4] = [16.0, 22.0, 28.0, 35.0];
/// Fewest characters of a clip's text (`ragchew-v1` texts have 42 to 78 characters, 12 to 20 words,
/// at every speed).
pub const OPEN_MIN_CHARS: usize = 42;
/// Most characters of a clip's text (the first sentence is kept within it as well when possible).
pub const OPEN_MAX_CHARS: usize = 78;

/// Lines that one text of [`gen_own_text`] is made of at most.
const OWN_LINES: usize = 8;

const SENTENCES: &str = include_str!("ragchew_open_sentences.txt");
const NAMES: &str = include_str!("ragchew_open_names.txt");
const TOWNS: &str = include_str!("ragchew_open_towns.txt");

/// Category names of the corpus that have a role in the course of an over.
pub(crate) const OPENING: &str = "OPENING";
pub(crate) const EXCHANGE: &str = "EXCHANGE";
pub(crate) const CLOSING: &str = "CLOSING";

/// Slots a template may contain, each as a whole word. A callsign may have a suffix after it that begins with a stroke (`{mycall}/P`, `{call}/QRP`): the word is the
/// filled slot and the suffix, and all of it is the place. The corpus has none, only sentences of one's own ([`gen_own_text`]).
pub const SLOTS: [&str; 11] = [
    "{call}", "{mycall}", "{name}", "{myname}", "{qth}", "{myqth}", "{rst}", "{pwr}", "{temp}",
    "{age}", "{years}",
];

/// The parsed corpus.
#[derive(Debug)]
pub struct Corpus {
    /// `(category, templates)` in file order.
    pub categories: Vec<(&'static str, Vec<&'static str>)>,
    /// First names (upper case).
    pub names: Vec<&'static str>,
    /// Town names (upper case).
    pub towns: Vec<&'static str>,
}

fn word_list(text: &'static str) -> Vec<&'static str> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

/// The corpus, parsed once from the embedded files.
pub fn corpus() -> &'static Corpus {
    static CORPUS: OnceLock<Corpus> = OnceLock::new();
    CORPUS.get_or_init(|| {
        let mut categories: Vec<(&'static str, Vec<&'static str>)> = Vec::new();
        for line in word_list(SENTENCES) {
            if let Some(name) = line.strip_prefix('@') {
                categories.push((name, Vec::new()));
            } else if let Some(last) = categories.last_mut() {
                last.1.push(line);
            }
        }
        Corpus {
            categories,
            names: word_list(NAMES),
            towns: word_list(TOWNS),
        }
    })
}

/// The values of the slots of one clip (one over of one QSO).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SlotValues {
    call: String,
    mycall: String,
    name: &'static str,
    myname: &'static str,
    qth: &'static str,
    myqth: &'static str,
    rst: u32,
    pwr: u32,
    temp: u32,
    age: u32,
    years: u32,
}

/// A callsign for which `is_known` is false, drawn from its own stream (`None` after 100 000
/// tries).
fn fresh_call(
    rng: &Rng,
    label: u64,
    other: Option<&str>,
    is_known: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let mut r = rng.fork(label);
    for _ in 0..100_000 {
        let c = gen_callsign(&mut r);
        if !is_known(&c) && other != Some(c.as_str()) {
            return Some(c);
        }
    }
    None
}

/// Draws the slot values; every slot has its own stream, so none depends on the sentences. The
/// callsigns are drawn without looking at any book, so that the sentences of a clip never depend
/// on it (`gen_open_text` replaces a known one afterwards, word for word, as `ragchew-v1` does).
pub(crate) fn draw_slots(rng: &Rng) -> Option<SlotValues> {
    let c = corpus();
    let call = fresh_call(rng, 1, None, &|_| false)?;
    let mycall = fresh_call(rng, 2, Some(&call), &|_| false)?;
    let pick = |label: u64, list: &[&'static str], not: Option<&str>| -> &'static str {
        let mut r = rng.fork(label);
        for _ in 0..1000 {
            let v = *r.pick(list);
            if Some(v) != not {
                return v;
            }
        }
        list.first().copied().unwrap_or("")
    };
    let name = pick(3, &c.names, None);
    let myname = pick(4, &c.names, Some(name));
    let qth = pick(5, &c.towns, None);
    let myqth = pick(6, &c.towns, Some(qth));
    const RSTS: [u32; 12] = [599, 589, 579, 569, 559, 549, 539, 479, 469, 459, 449, 339];
    const PWRS: [u32; 11] = [5, 10, 20, 25, 50, 75, 100, 200, 400, 500, 1000];
    Some(SlotValues {
        call,
        mycall,
        name,
        myname,
        qth,
        myqth,
        rst: *rng.fork(7).pick(&RSTS),
        pwr: *rng.fork(8).pick(&PWRS),
        temp: rng.fork(9).int_range(0, 37) as u32,
        age: rng.fork(10).int_range(18, 90) as u32,
        years: rng.fork(11).int_range(1, 61) as u32,
    })
}

/// The slot of a callsign and the suffix after it (`{mycall}/P`); any other word whole.
fn split_suffix(w: &str) -> (&str, &str) {
    let at = w.find('}').map_or(w.len(), |i| i + 1);
    match w.split_at(at) {
        (slot @ ("{call}" | "{mycall}"), suffix) if suffix.len() > 1 && suffix.starts_with('/') => {
            (slot, suffix)
        }
        _ => (w, ""),
    }
}

/// Whether `w` is the callsign `call` with a suffix (`SP9XYZ/P`).
fn has_suffix(w: &str, call: &str) -> bool {
    w.strip_prefix(call)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// A template with its slots filled.
pub(crate) fn fill(template: &str, v: &SlotValues) -> String {
    template
        .split(' ')
        .map(|w| match split_suffix(w) {
            ("{call}", suffix) if !suffix.is_empty() => format!("{}{suffix}", v.call),
            ("{mycall}", suffix) if !suffix.is_empty() => format!("{}{suffix}", v.mycall),
            (w, _) => fill_word(w, v),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A word of a template: the value of a slot, or the word itself.
fn fill_word(w: &str, v: &SlotValues) -> String {
    match w {
        "{call}" => v.call.clone(),
        "{mycall}" => v.mycall.clone(),
        "{name}" => v.name.to_string(),
        "{myname}" => v.myname.to_string(),
        "{qth}" => v.qth.to_string(),
        "{myqth}" => v.myqth.to_string(),
        "{rst}" => v.rst.to_string(),
        "{pwr}" => v.pwr.to_string(),
        "{temp}" => v.temp.to_string(),
        "{age}" => v.age.to_string(),
        "{years}" => v.years.to_string(),
        other => other.to_string(),
    }
}

/// What the generator writes at a place ([`Place`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceKind {
    /// The callsign of either station.
    Call,
    /// A first name.
    Name,
    /// A town.
    Town,
}

/// A callsign, a name or a town that the generator put into a text in place of a slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// What it is.
    pub kind: PlaceKind,
    /// Its first character in the text (counted from 0).
    pub start: usize,
    /// The word; its length is that of the place.
    pub value: String,
}

/// What each word of a template is once its slots are filled; a filled slot is one word.
fn kinds(template: &str) -> impl Iterator<Item = Option<PlaceKind>> + '_ {
    template
        .split_whitespace()
        .map(|w| match split_suffix(w).0 {
            "{call}" | "{mycall}" => Some(PlaceKind::Call),
            "{name}" | "{myname}" => Some(PlaceKind::Name),
            "{qth}" | "{myqth}" => Some(PlaceKind::Town),
            _ => None,
        })
}

/// The places in a text whose words, one space apart, are of these `kinds`.
fn places(text: &str, kinds: &[Option<PlaceKind>]) -> Vec<Place> {
    let mut start = 0;
    let mut out = Vec::new();
    for (word, kind) in text.split(' ').zip(kinds) {
        out.extend(kind.map(|kind| Place {
            kind,
            start,
            value: word.to_string(),
        }));
        start += word.chars().count() + 1;
    }
    out
}

/// The category after `cat` in the course of an over: an opening goes to the exchange or a topic,
/// the exchange to a topic, a topic stays, changes or closes, a closing stays on closing words.
pub(crate) fn next_category(c: &Corpus, cat: usize, rng: &mut Rng) -> usize {
    let n = c.categories.len();
    let is = |i: usize, name: &str| c.categories.get(i).is_some_and(|x| x.0 == name);
    let topics: Vec<usize> = (0..n)
        .filter(|&i| !is(i, OPENING) && !is(i, EXCHANGE) && !is(i, CLOSING))
        .collect();
    let any_topic = |rng: &mut Rng| {
        if topics.is_empty() {
            cat
        } else {
            *rng.pick(&topics)
        }
    };
    let closing = (0..n).find(|&i| is(i, CLOSING)).unwrap_or(cat);
    let exchange = (0..n).find(|&i| is(i, EXCHANGE)).unwrap_or(cat);
    if is(cat, OPENING) {
        match rng.choose_weighted(&[0.15, 0.40, 0.45]) {
            0 => cat,
            1 => exchange,
            _ => any_topic(rng),
        }
    } else if is(cat, EXCHANGE) {
        match rng.choose_weighted(&[0.30, 0.70]) {
            0 => cat,
            _ => any_topic(rng),
        }
    } else if is(cat, CLOSING) {
        cat
    } else {
        match rng.choose_weighted(&[0.40, 0.42, 0.18]) {
            0 => cat,
            1 => any_topic(rng),
            _ => closing,
        }
    }
}

/// The category an over starts in: opening, exchange, a topic or (rarely) a closing.
fn first_category(c: &Corpus, rng: &mut Rng) -> usize {
    let w: Vec<f64> = c
        .categories
        .iter()
        .map(|x| {
            if x.0 == OPENING || x.0 == EXCHANGE {
                3.0
            } else {
                1.0
            }
        })
        .collect();
    rng.choose_weighted(&w)
}

/// One over: sentences of the corpus joined by `=`, following the course of a QSO, until the text
/// has `min_chars` characters, never exceeding `max_chars` (a sentence that would overflow is
/// replaced by up to 20 others; when none of 20 fits the first, one is taken that does not). The
/// length is in characters, not seconds, so that the clips have the length of `ragchew-v1` clips
/// at every speed. `is_known` names callsigns the text must not contain (a book, a corpus): such a
/// callsign is replaced, after the sentences are chosen, by a fresh unknown one from its own
/// stream, so the book changes only the callsign words, never the sentences (as in
/// `ragchew-v1`). `None` only if no unknown callsign can be found.
pub fn gen_open_text(
    min_chars: usize,
    max_chars: usize,
    rng: &mut Rng,
    is_known: &dyn Fn(&str) -> bool,
) -> Option<TrafficText> {
    let c = corpus();
    let slots = draw_slots(rng)?;
    let mut cat = first_category(c, rng);
    let mut text = String::new();
    let mut used: Vec<&str> = Vec::new();
    loop {
        let templates = c
            .categories
            .get(cat)
            .map(|x| &x.1)
            .filter(|t| !t.is_empty())?;
        let mut taken = None;
        for _ in 0..20 {
            let t = *rng.pick(templates);
            if used.contains(&t) {
                continue;
            }
            let sentence = fill(t, &slots);
            let joined = if text.is_empty() {
                sentence
            } else {
                format!("{text} = {sentence}")
            };
            let d = joined.len();
            let fits = d <= max_chars;
            // a sentence that ends the over (`<SK>`, `<KN>`) only closes a clip that is long enough
            let ends_over = t.ends_with("<SK>") || t.ends_with("<KN>");
            if fits && (!ends_over || d >= min_chars) {
                taken = Some((t, joined));
                break;
            }
        }
        match taken {
            Some((t, joined)) => {
                used.push(t);
                text = joined;
            }
            None if text.is_empty() => {
                // no sentence fits the limits: take any one of the category
                let t = *rng.pick(templates);
                used.push(t);
                text = fill(t, &slots);
            }
            None => break,
        }
        if text.len() >= min_chars {
            break;
        }
        cat = next_category(c, cat, rng);
    }
    // `used` = the sentences of the text, with a `=` between two of them
    let mut of_words = Vec::new();
    for t in &used {
        if !of_words.is_empty() {
            of_words.push(None);
        }
        of_words.extend(kinds(t));
    }
    finish_text(text, slots, &of_words, rng, is_known)
}

/// The last step of an over's text: replaces the callsigns `is_known` knows, word for word, by
/// fresh unknown ones, and lists the callsigns that are in the text and the places of `kinds` (what each word is; empty = no places). A fork depends only on the
/// seed of `rng`, not on its draws, so the replacements do not depend on the sentences. `None`
/// only if no unknown callsign can be found.
pub(crate) fn finish_text(
    mut text: String,
    mut slots: SlotValues,
    kinds: &[Option<PlaceKind>],
    rng: &Rng,
    is_known: &dyn Fn(&str) -> bool,
) -> Option<TrafficText> {
    if is_known(&slots.call) || is_known(&slots.mycall) {
        let call = if is_known(&slots.call) {
            fresh_call(rng, 12, Some(&slots.mycall), is_known)?
        } else {
            slots.call.clone()
        };
        let mycall = if is_known(&slots.mycall) {
            fresh_call(rng, 13, Some(&call), is_known)?
        } else {
            slots.mycall.clone()
        };
        text = text
            .split(' ')
            .map(|w| {
                if w == slots.call {
                    call.clone()
                } else if w == slots.mycall {
                    mycall.clone()
                } else if has_suffix(w, &slots.call) {
                    w.replacen(&slots.call, &call, 1)
                } else if has_suffix(w, &slots.mycall) {
                    w.replacen(&slots.mycall, &mycall, 1)
                } else {
                    w.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        slots.call = call;
        slots.mycall = mycall;
    }
    let words: Vec<&str> = text.split(' ').collect();
    let mut callsigns: Vec<String> = Vec::new();
    for call in [&slots.call, &slots.mycall] {
        if words.contains(&call.as_str()) {
            callsigns.push(call.clone());
        }
    }
    // as they were sent with a suffix
    for w in &words {
        let is_new = !callsigns.iter().any(|c| c == w);
        if is_new && (has_suffix(w, &slots.call) || has_suffix(w, &slots.mycall)) {
            callsigns.push(w.to_string());
        }
    }
    Some(TrafficText {
        places: places(&text, kinds),
        text,
        callsigns,
        fields: Vec::new(),
    })
}

/// One over of sentences that are not those of the corpus, for a measurement (T74.3, T74.5): `texts` = a few sentences a line, joined by
/// `=`, with the slots of [`SLOTS`]. It begins at a sentence of a line drawn at random and goes on with the next lines while the text has at most
/// `max_chars` characters; a word is never cut, a sentence may be. `None` as for [`gen_open_text`], and without a line.
pub fn gen_own_text(
    texts: &[String],
    max_chars: usize,
    rng: &mut Rng,
    is_known: &dyn Fn(&str) -> bool,
) -> Option<TrafficText> {
    let slots = draw_slots(rng)?;
    if texts.is_empty() {
        return None;
    }
    let at = rng.int_range(0, texts.len() as i64) as usize;
    let mut words: Vec<String> = Vec::new();
    let mut of_words = Vec::new();
    let mut starts = Vec::new();
    for k in 0..OWN_LINES {
        if k > 0 {
            words.push("=".into());
            of_words.push(None);
        }
        let template = &texts[(at + k) % texts.len()];
        of_words.extend(kinds(template));
        let line = fill(template, &slots);
        for w in line.split_whitespace() {
            if k == 0 && words.last().is_none_or(|w| w == "=") {
                starts.push(words.len());
            }
            words.push(w.to_string());
        }
    }
    if starts.is_empty() {
        return None;
    }
    let mut text = String::new();
    let first = *rng.pick(&starts);
    for w in &words[first..] {
        if text.len() + 1 + w.len() > max_chars {
            break;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(w);
    }
    finish_text(
        text.trim_end_matches(" =").to_string(),
        slots,
        &of_words[first..],
        rng,
        is_known,
    )
}

/// A clip of the suite. `hand` selects the half (hand fist or machine keying), `snr_idx` the index
/// in `BENCH_SNRS`, `wpm_idx` the index in [`OPEN_WPMS`] (out of range is clamped), `clip` the clip
/// in its cell. The channel is that of `synthetic-v1/awgn` (carrier, tuning error, lead-in and
/// noise as in `ragchew-v1`); only the text and, for the hand half, the fist differ.
pub fn open_scenario(
    hand: bool,
    snr_idx: usize,
    wpm_idx: usize,
    clip: u32,
    is_known: &dyn Fn(&str) -> bool,
) -> Option<(Scenario, TrafficText)> {
    let text = |rng: &mut Rng| gen_open_text(OPEN_MIN_CHARS, OPEN_MAX_CHARS, rng, is_known);
    scenario_with(hand, snr_idx, wpm_idx, clip, text)
}

/// The clip of [`open_scenario`] with a text of [`gen_own_text`] in place of the one of the corpus: the same speeds, SNRs and seeds.
pub fn own_scenario(
    texts: &[String],
    hand: bool,
    snr_idx: usize,
    wpm_idx: usize,
    clip: u32,
    is_known: &dyn Fn(&str) -> bool,
) -> Option<(Scenario, TrafficText)> {
    let text = |rng: &mut Rng| gen_own_text(texts, OPEN_MAX_CHARS, rng, is_known);
    scenario_with(hand, snr_idx, wpm_idx, clip, text)
}

/// A clip whose text `text` draws.
fn scenario_with(
    hand: bool,
    snr_idx: usize,
    wpm_idx: usize,
    clip: u32,
    text: impl FnOnce(&mut Rng) -> Option<TrafficText>,
) -> Option<(Scenario, TrafficText)> {
    let wpm_idx = wpm_idx.min(OPEN_WPMS.len() - 1);
    let wpm = OPEN_WPMS[wpm_idx];
    let base = if hand {
        OPEN_SEED_HAND
    } else {
        OPEN_SEED_MACHINE
    };
    let mut sc = seeded_scenario(base, BenchCond::Awgn, snr_idx, wpm_idx, clip);
    let mut rng = Rng::from_seed(mix(sc.seed ^ 0x0BE9_C4E3)).fork(905);
    let text = text(&mut rng)?;
    sc.primary.fist = if hand {
        let mut r = rng.fork(906);
        let kind = if r.bool(0.5) {
            FistKind::Bug
        } else {
            FistKind::Straight
        };
        sample_fist(kind, wpm, &mut r)
    } else {
        Fist::machine(wpm)
    };
    sc.primary.text = text.text.clone();
    sc.callsigns = text.callsigns.clone();
    Some((sc, text))
}

/// The lead-in (s) of clip number `clip` of `ragchew-open-v1`: `base + 0.004 * (clip mod 4)`
/// (`base` is [`OPEN_LEAD_IN_BASE_S`] in the suite itself; the bench option may pass another).
pub fn open_lead_in_s(base: f64, clip: u32) -> f64 {
    base + OPEN_LEAD_IN_STEP_S * f64::from(clip % OPEN_LEAD_IN_PHASES)
}

/// A clip of `ragchew-open-v1`: [`open_scenario`] with the lead-in of [`open_lead_in_s`]
/// (`OPEN_LEAD_IN_BASE_S` plus the phase of the clip number). Same text, keying and callsigns
/// as the draft clip; the noise differs because it is tied to the start of the clip.
pub fn open_scenario_v1(
    hand: bool,
    snr_idx: usize,
    wpm_idx: usize,
    clip: u32,
    is_known: &dyn Fn(&str) -> bool,
) -> Option<(Scenario, TrafficText)> {
    let (mut sc, text) = open_scenario(hand, snr_idx, wpm_idx, clip, is_known)?;
    sc.lead_in_s = open_lead_in_s(OPEN_LEAD_IN_BASE_S, clip);
    Some((sc, text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::token::encode;
    use std::collections::BTreeSet;

    fn none(_: &str) -> bool {
        false
    }

    #[test]
    fn lead_in_rotates_by_clip_and_keeps_the_rest() {
        for clip in 0..8u32 {
            let want = 1.5 + 0.004 * f64::from(clip % 4);
            assert!((open_lead_in_s(OPEN_LEAD_IN_BASE_S, clip) - want).abs() < 1e-12);
            for hand in [false, true] {
                let (d, dt) = open_scenario(hand, 3, 1, clip, &none).unwrap();
                let (v, vt) = open_scenario_v1(hand, 3, 1, clip, &none).unwrap();
                assert!((d.lead_in_s - OPEN_LEAD_IN_BASE_S).abs() < 1e-12);
                assert!((v.lead_in_s - want).abs() < 1e-12);
                assert_eq!(dt.text, vt.text);
                let mut v2 = v.clone();
                v2.lead_in_s = d.lead_in_s;
                assert_eq!(
                    serde_json::to_string(&d).unwrap(),
                    serde_json::to_string(&v2).unwrap()
                );
            }
        }
    }

    fn letters(w: &str) -> bool {
        !w.is_empty() && w.chars().all(|c| c.is_ascii_uppercase())
    }

    #[test]
    fn corpus_meets_the_numbers_of_the_task() {
        let c = corpus();
        let templates: BTreeSet<&str> = c
            .categories
            .iter()
            .flat_map(|x| x.1.iter().copied())
            .collect();
        let total: usize = c.categories.iter().map(|x| x.1.len()).sum();
        assert!(templates.len() >= 400, "{} templates", templates.len());
        assert_eq!(templates.len(), total, "duplicate templates");
        assert!(c.names.len() >= 60 && c.towns.len() >= 60);
        assert_eq!(c.names.iter().collect::<BTreeSet<_>>().len(), c.names.len());
        assert_eq!(c.towns.iter().collect::<BTreeSet<_>>().len(), c.towns.len());
        // ordinary words: letters only (a question mark on a short word is allowed), no slot
        let (mut all, mut long) = (0usize, 0usize);
        let mut vocab: BTreeSet<&str> = BTreeSet::new();
        for t in &templates {
            for w in t.split(' ') {
                let w = w.strip_suffix('?').map_or(w, |s| {
                    assert!(s.len() <= 4, "question mark on a long word: {w} in {t}");
                    s
                });
                if letters(w) {
                    all += 1;
                    if w.len() >= 5 {
                        long += 1;
                        vocab.insert(w);
                    }
                }
            }
        }
        assert!(vocab.len() >= 600, "{} distinct long words", vocab.len());
        assert!(
            long as f64 >= 0.15 * all as f64,
            "long-word share {long}/{all}"
        );
    }

    #[test]
    fn templates_use_only_known_slots_whole_and_the_alphabet() {
        let c = corpus();
        for cat in [OPENING, EXCHANGE, CLOSING] {
            assert!(c.categories.iter().any(|x| x.0 == cat), "{cat}");
        }
        for (cat, ts) in &c.categories {
            assert!(!ts.is_empty(), "{cat}");
            for t in ts {
                assert!(!t.contains("  ") && t.trim() == *t, "spacing in {t}");
                for w in t.split(' ') {
                    if w.contains('{') || w.contains('}') {
                        assert!(SLOTS.contains(&w), "slot {w} in {t}");
                    }
                }
                encode(&fill(t, &draw_slots(&Rng::from_seed(1)).unwrap()))
                    .unwrap_or_else(|e| panic!("{t}: {e}"));
            }
        }
        for n in c.names.iter().chain(&c.towns) {
            assert!(letters(n), "{n}");
        }
    }

    #[test]
    fn every_slot_is_filled_and_the_text_is_sendable() {
        for seed in 0..400u64 {
            let t = gen_open_text(
                OPEN_MIN_CHARS,
                OPEN_MAX_CHARS,
                &mut Rng::from_seed(seed),
                &none,
            )
            .unwrap();
            assert!(!t.text.contains('{') && !t.text.contains('}'), "{}", t.text);
            assert!(encode(&t.text).is_ok(), "{}", t.text);
            let w: Vec<&str> = t.text.split(' ').collect();
            for c in &t.callsigns {
                assert!(w.contains(&c.as_str()), "{c} in {}", t.text);
            }
        }
    }

    #[test]
    fn a_callsign_slot_may_have_a_suffix() {
        let texts = ["{call}/QRP DE {mycall}/P = NAME {myname} = UR {rst}"].map(String::from);
        for clip in 0..20 {
            let (_, plain) = own_scenario(&texts, true, 4, 1, clip, &none).unwrap();
            // the callsigns with their suffix are replaced as well when the book knows them
            let known: BTreeSet<String> = plain.callsigns.iter().map(|c| base(c)).collect();
            let is_known = |w: &str| known.contains(w);
            let (_, fresh) = own_scenario(&texts, true, 4, 1, clip, &is_known).unwrap();
            for (t, of_book) in [(&plain, true), (&fresh, false)] {
                assert!(!t.text.contains('{') && encode(&t.text).is_ok());
                let sent = |s: &str| t.text.split(' ').find(|w| w.ends_with(s)).map(String::from);
                let calls: Vec<String> = [sent("/QRP"), sent("/P")].into_iter().flatten().collect();
                let mut listed = t.callsigns.clone();
                listed.sort();
                let mut wanted = calls.clone();
                wanted.sort();
                assert_eq!(listed, wanted, "{}", t.text);
                for c in &calls {
                    assert_eq!(known.contains(&base(c)), of_book, "{c}");
                    // the place is the whole word
                    let place = t.places.iter().find(|p| &p.value == c).unwrap();
                    assert_eq!(place.kind, PlaceKind::Call);
                    assert_eq!(&t.text[place.start..place.start + c.len()], c);
                }
            }
        }
        // no other word is a slot with a suffix
        for w in ["{name}/P", "{mycall}P", "{mycall}/", "SP9XYZ/P"] {
            assert_eq!(split_suffix(w), (w, ""));
        }
    }

    /// A callsign without the suffix of [`a_callsign_slot_may_have_a_suffix`].
    fn base(call: &str) -> String {
        let at = call.rfind('/').unwrap();
        call[..at].to_string()
    }

    #[test]
    fn own_texts_take_the_place_of_the_corpus_and_change_nothing_else() {
        let texts = ["ALFA BRAVO {name} = CHARLIE {rst}", "DELTA {mycall}"].map(String::from);
        let mut firsts = BTreeSet::new();
        for clip in 0..20 {
            let (own, t) = own_scenario(&texts, true, 4, 1, clip, &none).unwrap();
            let (open, _) = open_scenario(true, 4, 1, clip, &none).unwrap();
            assert!(t.text.len() <= OPEN_MAX_CHARS && encode(&t.text).is_ok());
            assert!(
                !t.text.contains('{') && !t.text.ends_with('='),
                "{}",
                t.text
            );
            assert_eq!((own.seed, own.snr_db), (open.seed, open.snr_db));
            assert_eq!(t.callsigns.len(), usize::from(t.text.contains("DELTA")));
            firsts.insert(t.text.split(' ').next().unwrap().to_string());
        }
        // it begins at any sentence, not only at that of a line
        let want = ["ALFA", "CHARLIE", "DELTA"].map(String::from);
        assert_eq!(firsts, BTreeSet::from(want));
        assert!(own_scenario(&[], true, 4, 1, 0, &none).is_none());
    }

    /// T74.6: the places hold what the slots became, also when a known callsign was replaced, and every such value has its place.
    #[test]
    fn the_places_hold_the_callsigns_names_and_towns_of_the_text() {
        let own = [
            "{call} DE {mycall} = OP {name} QTH {myqth}",
            "ALFA  {qth} = {myname} {myname} = {mycall} <SK>",
        ]
        .map(String::from);
        let known = |w: &str| w.starts_with(|c| c < 'M');
        let mut found = 0;
        for seed in 0..200 {
            for is_known in [&none as &dyn Fn(&str) -> bool, &known] {
                let rng = || Rng::from_seed(seed);
                for t in [
                    gen_open_text(OPEN_MIN_CHARS, OPEN_MAX_CHARS, &mut rng(), is_known).unwrap(),
                    gen_own_text(&own, OPEN_MAX_CHARS, &mut rng(), is_known).unwrap(),
                ] {
                    for p in &t.places {
                        assert_eq!(t.text[p.start..].split(' ').next(), Some(&*p.value));
                        let is_in = match p.kind {
                            PlaceKind::Call => t.callsigns.contains(&p.value),
                            PlaceKind::Name => corpus().names.contains(&&*p.value),
                            PlaceKind::Town => corpus().towns.contains(&&*p.value),
                        };
                        assert!(is_in, "{p:?} in {}", t.text);
                    }
                    let calls = |w: &&str| t.callsigns.iter().any(|c| c == w);
                    let places = t.places.iter().filter(|p| p.kind == PlaceKind::Call);
                    assert_eq!(places.count(), t.text.split(' ').filter(calls).count());
                    found += t.places.len();
                    assert!(!t.callsigns.iter().any(|c| is_known(c)));
                }
            }
        }
        assert!(found > 1000, "{found}");
    }

    /// T74.6: the texts are those from before the places were given out (the same seeds, read off the program of 629f3c91).
    #[test]
    fn the_places_changed_no_text() {
        let own = ["ALFA BRAVO {name} = CHARLIE {rst}", "DELTA {mycall} {qth}"].map(String::from);
        let texts: Vec<String> = (0..200)
            .flat_map(|seed| {
                let rng = || Rng::from_seed(seed);
                [
                    gen_open_text(OPEN_MIN_CHARS, OPEN_MAX_CHARS, &mut rng(), &none),
                    gen_own_text(&own, OPEN_MAX_CHARS, &mut rng(), &none),
                ]
            })
            .map(|t| t.unwrap().text)
            .collect();
        let sum = (texts.join("|").bytes()).fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        assert_eq!(sum, 11_060_415_874_201_620_770);
    }

    #[test]
    fn same_seed_same_clip_and_other_clip_other_text() {
        for hand in [false, true] {
            let a = open_scenario(hand, 4, 1, 3, &none).unwrap();
            let b = open_scenario(hand, 4, 1, 3, &none).unwrap();
            assert_eq!(a.0, b.0);
            assert_eq!(a.1, b.1);
            let texts: BTreeSet<String> = (0..40)
                .map(|clip| open_scenario(hand, 4, 1, clip, &none).unwrap().1.text)
                .collect();
            assert_eq!(texts.len(), 40, "every clip index gives its own text");
        }
    }

    #[test]
    fn halves_differ_in_keying_and_text_and_follow_the_grid() {
        for (wi, &w) in OPEN_WPMS.iter().enumerate() {
            let (m, _) = open_scenario(false, 2, wi, 0, &none).unwrap();
            let (h, _) = open_scenario(true, 2, wi, 0, &none).unwrap();
            assert_eq!(m.primary.fist.kind, FistKind::Machine);
            assert!(matches!(
                h.primary.fist.kind,
                FistKind::Bug | FistKind::Straight
            ));
            assert!((m.primary.fist.wpm - w).abs() < 1e-9);
            assert!((h.primary.fist.wpm - w).abs() < 1e-9);
            assert_ne!(m.primary.text, h.primary.text);
            assert!((m.snr_db - crate::bench::BENCH_SNRS[2]).abs() < 1e-9);
        }
        let kinds: BTreeSet<String> = (0..40)
            .map(|c| {
                format!(
                    "{:?}",
                    open_scenario(true, 0, 0, c, &none)
                        .unwrap()
                        .0
                        .primary
                        .fist
                        .kind
                )
            })
            .collect();
        assert_eq!(kinds.len(), 2, "bug and straight key both occur");
    }

    #[test]
    fn known_callsigns_are_avoided_without_changing_the_rest() {
        let mut replaced = 0;
        for clip in 0..1000u32 {
            let (plain, t) = open_scenario(clip % 2 == 0, 4, 1, clip, &none).unwrap();
            if t.callsigns.is_empty() {
                continue;
            }
            // the book knows the first callsign of the clip (and, every third clip, both)
            let known: BTreeSet<String> = t
                .callsigns
                .iter()
                .take(if clip % 3 == 0 { 2 } else { 1 })
                .cloned()
                .collect();
            let is_known = |c: &str| known.contains(c);
            let (other, t2) = open_scenario(clip % 2 == 0, 4, 1, clip, &is_known).unwrap();
            for c in &t2.callsigns {
                assert!(!known.contains(c), "{c}");
            }
            assert_ne!(plain.primary.text, other.primary.text);
            assert_eq!(plain.primary.fist, other.primary.fist);
            // the sentences are the same: only the words that were known callsigns differ
            let (new_w, old_w): (Vec<&str>, Vec<&str>) =
                (t2.text.split(' ').collect(), t.text.split(' ').collect());
            assert_eq!(new_w.len(), old_w.len(), "{} / {}", t2.text, t.text);
            for (n, o) in new_w.iter().zip(&old_w) {
                assert!(n == o || known.contains(*o), "{n} / {o}");
                if known.contains(*o) {
                    assert!(cw_core::score::callsign_shaped(n), "{n}");
                }
            }
            replaced += 1;
        }
        assert!(replaced >= 15, "{replaced} clips with a callsign");
    }

    #[test]
    fn templates_hold_no_callsign_shaped_word() {
        // callsigns come only from the slots: no fixed word mixes letters and digits
        for (_, ts) in &corpus().categories {
            for t in ts {
                for w in t.split(' ').filter(|w| !SLOTS.contains(w)) {
                    let w = w.trim_end_matches('?');
                    let digit = w.chars().any(|c| c.is_ascii_digit());
                    let letter = w.chars().any(|c| c.is_ascii_alphabetic());
                    assert!(!(digit && letter), "{w} in {t}");
                    assert!(!cw_core::score::callsign_shaped(w), "{w} in {t}");
                }
            }
        }
    }

    #[test]
    fn texts_are_as_long_as_the_ragchew_clips() {
        let (mut within, mut words, mut sentences) = (0usize, 0usize, 0usize);
        for seed in 0..400u64 {
            let t = gen_open_text(
                OPEN_MIN_CHARS,
                OPEN_MAX_CHARS,
                &mut Rng::from_seed(seed),
                &none,
            )
            .unwrap();
            if (OPEN_MIN_CHARS..=OPEN_MAX_CHARS).contains(&t.text.len()) {
                within += 1;
            }
            words += t.text.split(' ').count();
            sentences += t.text.split(" = ").count();
        }
        assert!(within >= 380, "{within}/400 within the limits");
        let mean_words = words as f64 / 400.0;
        assert!((12.0..=20.0).contains(&mean_words), "{mean_words} words");
        assert!(sentences as f64 / 400.0 > 1.5, "a clip is a few sentences");
    }
}
