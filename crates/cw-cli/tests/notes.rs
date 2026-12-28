//! The notes of a ragchew QSO on the texts of the two open-text suites (T67.38c): how many values are right, wrong and not found.

use cw_core::decoder::DecodedChar;
use cw_lang::qsonotes::{NoteField, QsoNotes};
use cw_sim::bench::BENCH_SNRS;
use cw_sim::ragchew_long::{long_scenario, LONG_SNR_IDX, LONG_WPMS};
use cw_sim::ragchew_open::{open_scenario, OPEN_WPMS};

const FIELDS: [NoteField; 6] = [
    NoteField::Name,
    NoteField::Qth,
    NoteField::Rig,
    NoteField::Ant,
    NoteField::Pwr,
    NoteField::RstForMe,
];

/// What the sender says of itself in `text`: every right value of `field`, by the words of the sentences of the corpus.
fn truth(field: NoteField, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let sentences: Vec<&str> = text.split(" = ").collect();
    let after = |s: &str, starts: &[&str]| {
        starts
            .iter()
            .find_map(|p| s.strip_prefix(p))
            .map(|r| r.split(" ES ").next().unwrap_or(r).to_string())
    };
    for (i, s) in sentences.iter().enumerate() {
        match field {
            NoteField::Name => {
                out.extend(after(
                    s,
                    &["NAME HR IS ", "MY NAME IS ", "NAME IS ", "NAME ", "OP "],
                ));
            }
            // "QTH <town> = THAT IS A NICE PLACE" is the town of the other station
            NoteField::Qth if sentences.get(i + 1) != Some(&"THAT IS A NICE PLACE") => {
                let own = s
                    .split_once(" ES QTH IS ")
                    .filter(|_| s.starts_with("NAME"));
                out.extend(own.map(|x| x.1.to_string()));
                out.extend(after(s, &["QTH HR IS ", "QTH IS ", "QTH "]));
            }
            NoteField::Rig => {
                let r = after(s, &["RIG HR IS ", "RIG IS ", "MY RIG IS "]);
                let known = [
                    "HOMEBREW",
                    "KENWOOD",
                    "YAESU",
                    "ELECRAFT",
                    "QRP TRANSCEIVER",
                ];
                out.extend(r.and_then(|r| {
                    known
                        .iter()
                        .find(|k| r.contains(**k))
                        .map(|k| k.to_string())
                }));
            }
            NoteField::Ant => {
                let r = s
                    .split_once("ANT IS A ")
                    .or_else(|| s.split_once("ANT HR IS A "));
                let known = ["DIPOLE", "LOOP", "VERTICAL"];
                out.extend(r.and_then(|r| {
                    known
                        .iter()
                        .find(|k| r.1.contains(**k))
                        .map(|k| k.to_string())
                }));
            }
            NoteField::Pwr => {
                let r = after(s, &["PWR HR IS ", "PWR IS "]);
                out.extend(r.and_then(|r| {
                    r.split(' ')
                        .next()
                        .filter(|w| w.parse::<u32>().is_ok())
                        .map(String::from)
                }));
            }
            NoteField::RstForMe => {
                out.extend(after(s, &["RST ", "UR RST IS "]).map(|r| r[..3].to_string()));
            }
            _ => {}
        }
    }
    out
}

/// Right, wrong and not found values of every field of [`FIELDS`] after each text.
fn count(texts: &[String]) -> [[usize; 3]; 6] {
    let mut n = [[0; 3]; 6];
    for text in texts {
        let mut notes = QsoNotes::new(None);
        let tokens = cw_core::token::encode_lossy(&format!("{text} "));
        for (i, token) in tokens.into_iter().enumerate() {
            notes.push(0, &DecodedChar::new(token, 1.0 + 0.1 * i as f64, 0.99));
        }
        notes.end_channel(0);
        let view = notes.view();
        for (f, n) in FIELDS.into_iter().zip(&mut n) {
            let want = truth(f, text);
            let is_part = matches!(f, NoteField::Rig | NoteField::Ant);
            let got = view.text(f);
            let right = want.iter().any(|w| {
                if is_part {
                    got.contains(w.as_str())
                } else {
                    got == w
                }
            });
            match (right, got.is_empty()) {
                (true, _) => n[0] += 1,
                (_, false) => n[1] += 1,
                _ => n[2] += usize::from(!want.is_empty()),
            }
        }
    }
    n
}

fn suites() -> [(&'static str, Vec<String>); 2] {
    let (mut open, mut long) = (Vec::new(), Vec::new());
    for hand in [false, true] {
        for wpm in 0..OPEN_WPMS.len() {
            for snr in 0..BENCH_SNRS.len() {
                open.extend(
                    (0..25)
                        .filter_map(|c| Some(open_scenario(hand, snr, wpm, c, &|_| false)?.1.text)),
                );
            }
        }
        for wpm in 0..LONG_WPMS.len() {
            for snr in LONG_SNR_IDX {
                long.extend(
                    (0..4)
                        .filter_map(|c| Some(long_scenario(hand, snr, wpm, c, &|_| false)?.1.text)),
                );
            }
        }
    }
    [("open", open), ("long", long)]
}

/// Right values before T67.38c, which no change may lose, and the most wrong ones since, for every field of [`FIELDS`].
const LIMITS: [[[usize; 2]; 6]; 2] = [
    [[79, 14], [43, 22], [11, 0], [17, 0], [19, 0], [29, 0]],
    [[6, 0], [5, 1], [6, 0], [18, 0], [13, 0], [5, 0]],
];

#[test]
fn the_notes_of_the_open_texts_lose_no_right_value() {
    for ((name, texts), limits) in suites().iter().zip(LIMITS) {
        println!("{name}: {} texts", texts.len());
        for ((f, n), [least, most]) in FIELDS.iter().zip(count(texts)).zip(limits) {
            println!("{f:?}: right {} wrong {} missing {}", n[0], n[1], n[2]);
            assert!(n[0] >= least && n[1] <= most, "{name} {f:?}: {n:?}");
        }
    }
}
