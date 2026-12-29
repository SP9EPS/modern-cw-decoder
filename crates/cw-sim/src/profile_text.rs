//! Text for the profile benchmark suites (T10.6): contest traffic with a chosen exchange format,
//! DX operation with a fixed expedition callsign, and plain-language ragchew. Separate from
//! `textgen`, whose generators (and the frozen suites built on them) stay exactly as they are.

use crate::textgen::{gen_callsign, gen_message, nominal_duration_s, MessageKind};
use cw_core::rng::Rng;

/// The expedition's callsign in the `dx-v1` suite (the same in every clip, so that one profile
/// setting fits the whole suite). Not a callsign of the generator's own distribution.
pub const DX_CALL: &str = "3Y0J";

/// Kind of traffic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Traffic {
    /// Contest QSOs, exchange = report + CQ zone.
    ContestZone,
    /// Contest QSOs, exchange = report + serial number.
    ContestSerial,
    /// An expedition calling and working stations.
    Dx,
    /// Plain-language QSO text.
    Ragchew,
}

/// A generated text with what the benchmark scores.
#[derive(Clone, Debug, PartialEq)]
pub struct TrafficText {
    /// The text.
    pub text: String,
    /// Callsigns of stations (not the expedition) that appear as whole words.
    pub callsigns: Vec<String>,
    /// Exchange fields (or, for DX, the expedition's callsign) that appear as whole words.
    pub fields: Vec<String>,
    /// Where the callsigns, names and towns of a conversation stand (`ragchew-open` only, T74.6; empty for the other suites).
    pub places: Vec<crate::ragchew_open::Place>,
}

const CONTEST_CQ: &[(f64, &str)] = &[
    (3.0, "CQ TEST {c} {c1}"),
    (2.0, "TEST {c}"),
    (1.0, "CQ {c} TEST"),
];
const CONTEST_CALLER: &[(f64, &str)] = &[(4.0, "{c}"), (2.0, "{c} {c1}")];
const CONTEST_REPORT: &[(f64, &str)] = &[
    (3.0, "{c} 5NN {x}"),
    (2.0, "TU 5NN {x}"),
    (1.0, "R 5NN {x}"),
    (1.0, "5NN {x} {x}"),
    (1.0, "{c} 599 {x}"),
    (1.0, "{c} ENN {x}"),
    (1.0, "UR 5NN {x} {x}"),
];
const CONTEST_ENDING: &[(f64, &str)] = &[(3.0, "TU {c}"), (2.0, "TU"), (1.0, "73"), (1.0, "EE")];
const DX_TEMPLATES: &[(f64, &str)] = &[
    (3.0, "CQ {dx} UP"),
    (3.0, "{dx} UP {u}"),
    (1.0, "CQ DX DE {dx} {dx} K"),
    (3.0, "{c} TU 5NN"),
    (2.0, "{c} {c1}"),
    (2.0, "TU {c}"),
    (1.0, "QRZ? {dx}"),
    (1.0, "{c} 5NN TU"),
];

const DX_CALLING: &[(f64, &str)] = &[
    (3.0, "CQ {dx} UP"),
    (3.0, "{dx} UP {u}"),
    (1.0, "CQ DX DE {dx} {dx} K"),
    (1.0, "QRZ? {dx}"),
];

/// A zone (1-40, two digits, 30% of them with the cut numbers T = 0 and A = 1) or a serial number
/// (001-2999, 30% with T = 0 and N = 9).
fn gen_field(kind: Traffic, rng: &mut Rng) -> String {
    let cut = |s: String, pairs: &[(char, char)]| -> String {
        s.chars()
            .map(|c| pairs.iter().find(|p| p.0 == c).map_or(c, |p| p.1))
            .collect()
    };
    match kind {
        Traffic::ContestSerial => {
            let s = format!("{:03}", rng.int_range(1, 3000));
            if rng.bool(0.3) {
                cut(s, &[('0', 'T'), ('9', 'N')])
            } else {
                s
            }
        }
        _ => {
            let z = format!("{:02}", rng.int_range(1, 41));
            if rng.bool(0.3) {
                cut(z, &[('0', 'T'), ('1', 'A')])
            } else {
                z
            }
        }
    }
}

/// One message: `(text, callsigns, fields)`. The `first` message of a contest clip is a report and
/// the first of a DX clip names the expedition, so that every clip has something to score.
fn gen_one(kind: Traffic, rng: &mut Rng, first: bool) -> (String, Vec<String>, Vec<String>) {
    match kind {
        Traffic::Ragchew => {
            let m = gen_message(MessageKind::Ragchew, rng);
            (m.text, m.callsigns, Vec::new())
        }
        Traffic::ContestZone | Traffic::ContestSerial | Traffic::Dx => {
            let template = match kind {
                Traffic::Dx if first => *rng.pick_weighted(DX_CALLING),
                Traffic::Dx => *rng.pick_weighted(DX_TEMPLATES),
                _ if first => *rng.pick_weighted(CONTEST_REPORT),
                _ => match rng.choose_weighted(&[2.0, 2.0, 5.0, 2.0]) {
                    0 => *rng.pick_weighted(CONTEST_CQ),
                    1 => *rng.pick_weighted(CONTEST_CALLER),
                    2 => *rng.pick_weighted(CONTEST_REPORT),
                    _ => *rng.pick_weighted(CONTEST_ENDING),
                },
            };
            let mut words = Vec::new();
            let (mut last_c, mut x) = (String::new(), None::<String>);
            let (mut calls, mut fields) = (Vec::new(), Vec::new());
            for w in template.split(' ') {
                let word = match w {
                    "{c}" => {
                        last_c = gen_callsign(rng);
                        calls.push(last_c.clone());
                        last_c.clone()
                    }
                    "{c1}" => last_c.clone(),
                    "{x}" => {
                        let v = x.get_or_insert_with(|| gen_field(kind, rng)).clone();
                        if !fields.contains(&v) {
                            fields.push(v.clone());
                        }
                        v
                    }
                    "{dx}" => {
                        if !fields.iter().any(|f| f == DX_CALL) {
                            fields.push(DX_CALL.to_string());
                        }
                        DX_CALL.to_string()
                    }
                    "{u}" => rng.int_range(1, 10).to_string(),
                    other => other.to_string(),
                };
                words.push(word);
            }
            (words.join(" "), calls, fields)
        }
    }
}

/// Messages of `kind` joined with spaces until the keying time at `wpm` reaches `min_s`, never
/// exceeding `max_s` (the first message may; a message that would overflow is replaced by up to
/// 20 others).
pub fn gen_traffic(kind: Traffic, wpm: f64, min_s: f64, max_s: f64, rng: &mut Rng) -> TrafficText {
    let (text, mut callsigns, mut fields) = gen_one(kind, rng, true);
    let mut text = text;
    while nominal_duration_s(&text, wpm) < min_s {
        let mut extended = false;
        for _ in 0..20 {
            let (t, c, f) = gen_one(kind, rng, false);
            let joined = format!("{text} {t}");
            if nominal_duration_s(&joined, wpm) <= max_s {
                text = joined;
                for x in c {
                    if !callsigns.contains(&x) {
                        callsigns.push(x);
                    }
                }
                for x in f {
                    if !fields.contains(&x) {
                        fields.push(x);
                    }
                }
                extended = true;
                break;
            }
        }
        if !extended {
            break;
        }
    }
    TrafficText {
        text,
        callsigns,
        fields,
        places: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(t: &TrafficText) -> Vec<&str> {
        t.text.split(' ').collect()
    }

    fn make(kind: Traffic, seed: u64) -> TrafficText {
        gen_traffic(kind, 25.0, 6.0, 10.0, &mut Rng::from_seed(seed))
    }

    #[test]
    fn deterministic_and_labels_are_whole_words_of_the_text() {
        for kind in [
            Traffic::ContestZone,
            Traffic::ContestSerial,
            Traffic::Dx,
            Traffic::Ragchew,
        ] {
            for seed in 0..60 {
                let a = make(kind, seed);
                assert_eq!(a, make(kind, seed));
                let w = words(&a);
                assert!(!a.text.is_empty());
                for c in &a.callsigns {
                    assert!(w.contains(&c.as_str()), "{kind:?} {c} in {}", a.text);
                }
                for f in &a.fields {
                    assert!(w.contains(&f.as_str()), "{kind:?} {f} in {}", a.text);
                }
                assert!(nominal_duration_s(&a.text, 25.0) >= 3.0, "{}", a.text);
            }
        }
    }

    #[test]
    fn contest_fields_are_valid_zones_or_serials_and_follow_a_report() {
        let cut = |w: &str| -> Option<u32> {
            w.chars().try_fold(0u32, |v, c| {
                let d = match c {
                    '0'..='9' => c.to_digit(10)?,
                    'T' => 0,
                    'A' => 1,
                    'N' => 9,
                    _ => return None,
                };
                Some(v * 10 + d)
            })
        };
        for seed in 0..80 {
            let z = make(Traffic::ContestZone, seed);
            let s = make(Traffic::ContestSerial, seed);
            assert!(!z.fields.is_empty() && !s.fields.is_empty());
            for f in &z.fields {
                assert!(
                    f.len() == 2 && (1..=40).contains(&cut(f).unwrap()),
                    "zone {f}"
                );
            }
            for f in &s.fields {
                assert!(
                    (3..=4).contains(&f.len()) && cut(f).unwrap() >= 1,
                    "serial {f}"
                );
            }
            // every field sits right after a report word (or repeats the field after it)
            for t in [&z, &s] {
                let w = words(t);
                for (i, x) in w.iter().enumerate() {
                    if t.fields.iter().any(|f| f == x) && i >= 1 {
                        let prev = w[i - 1];
                        assert!(
                            matches!(prev, "5NN" | "599" | "ENN")
                                || t.fields.iter().any(|f| f == prev),
                            "{} / {x}",
                            t.text
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn dx_traffic_repeats_the_expedition_call_and_ragchew_has_no_fields() {
        let mut with_call = 0;
        for seed in 0..60 {
            let d = make(Traffic::Dx, seed);
            if d.fields == vec![DX_CALL.to_string()] {
                with_call += 1;
            }
            assert!(!d.callsigns.contains(&DX_CALL.to_string()));
            assert!(make(Traffic::Ragchew, seed).fields.is_empty());
        }
        assert_eq!(with_call, 60);
    }
}
