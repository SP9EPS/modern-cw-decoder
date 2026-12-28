//! Clips for the space between two transmissions (T67.23; `docs/results/t6723-odstep.md`): `gap_clips MASTER.SCP OUT SEED CLIPS [KIND]` writes WAV files and
//! `clips.jsonl` with the text that was sent. No frozen suite.
//!
//! - `spread-W`: letters at 18 WPM, spaced as at W WPM (Farnsworth); `slow-W`: plain sending at W WPM;
//! - `learner-W`: a fast station, 1.6 to 2.9 s of silence, and `spread-W`; `later-W`: the same with 3.2 to 6 s;
//! - `joined-W`, `plain-W`: words that begin with a known one and go on, `5NN14` and callsigns that are not on the list (`K1AB` and one more letter),
//!   spaced as `spread-W` and `slow-W`; only when KIND asks for them, because no threshold counts them;
//! - `waits`: a callsign with 1.6 to 2.8 s of silence inside; `answer`: two or three stations with 1.6 to 2.8 s between their texts.

use cw_core::consts::FS;
use cw_core::rng::{mix, Rng};
use cw_sim::fading::Fading;
use cw_sim::keying::{key_text, Fist};
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{QrmStation, Scenario, Station};
use cw_sim::tx::TxParams;
use cw_sim::wav::write_wav_i16;
use std::error::Error;
use std::io::Write;
use std::path::Path;

/// Noise before the first station and after the last one (s).
const LEAD_S: f64 = 3.0;

/// Machine keying at `wpm` with the gaps between letters and words of `spacing` WPM.
fn spread(wpm: f64, spacing: f64) -> Fist {
    // 31 of the 50 dots of PARIS belong to the signs, the rest (four gaps of 3 and one of 7) to the gaps
    let dot_s = 1.2 / wpm;
    let unit = (60.0 / spacing - 31.0 * dot_s) / 19.0 / dot_s;
    Fist {
        char_gap: 3.0 * unit,
        word_gap: 7.0 * unit,
        ..Fist::machine(wpm)
    }
}

/// One of these.
fn pick<'a>(from: &[&'a str], rng: &mut Rng) -> &'a str {
    from[((rng.f64() * from.len() as f64) as usize).min(from.len() - 1)]
}

/// What a learner sends: words with long and short signs.
fn lesson(calls: &[&str], rng: &mut Rng) -> String {
    let words = [
        "JOY", "QTH", "10", "2010", "YOKO", "NAME", "OJ0", "RST", "599", "TEST", "PARIS", "EE",
        "QRL", "J1", "THE", "19", "ANT", "R1",
    ];
    let mut out = format!("DE {}", pick(calls, rng));
    for _ in 0..3 {
        out = format!("{out} {}", pick(&words, rng));
    }
    out
}

/// Words that begin with a report or a callsign of the list and go on, or end with one.
fn joined(calls: &[&str], rng: &mut Rng) -> String {
    let mut out = "R".to_string();
    for _ in 0..3 {
        let word = match (rng.f64() * 4.0) as u32 {
            0 => format!("5NN{}", 1 + (rng.f64() * 2000.0) as u32),
            1 => format!("599{:03}", 1 + (rng.f64() * 400.0) as u32),
            n => loop {
                let one = pick(calls, rng);
                let word = if n == 2 {
                    format!("{one}{}", pick(&["Q", "Y", "J", "X", "C"], rng))
                } else {
                    format!("{}{one}", pick(&["E", "D", "O", "S", "H"], rng))
                };
                if one.len() < 6 && !calls.contains(&word.as_str()) {
                    break word;
                }
            },
        };
        out = format!("{out} {word}");
    }
    out
}

/// What a fast station sends.
fn call(calls: &[&str], rng: &mut Rng) -> String {
    match (rng.f64() * 4.0) as u32 {
        0 => format!("CQ TEST {}", pick(calls, rng)),
        1 => pick(calls, rng).to_string(),
        2 => format!("{} 5NN", pick(calls, rng)),
        _ => format!("TU {}", pick(calls, rng)),
    }
}

/// The texts of a clip: the silence before each (s), the text and the keying. A text after a space is another word.
fn texts(kind: &str, wpm: f64, calls: &[&str], rng: &mut Rng) -> Vec<(f64, String, Fist)> {
    let fast = Fist::machine(rng.range(24.0, 36.0));
    match kind {
        "spread" => vec![(0.0, lesson(calls, rng), spread(18.0, wpm))],
        "joined" => vec![(0.0, joined(calls, rng), spread(18.0, wpm))],
        "plain" => vec![(0.0, joined(calls, rng), Fist::machine(wpm))],
        "slow" => vec![(0.0, lesson(calls, rng), Fist::machine(wpm))],
        "learner" | "later" => {
            let gap_s = if kind == "later" {
                rng.range(3.2, 6.0)
            } else {
                rng.range(1.6, 2.9)
            };
            vec![
                (0.0, call(calls, rng), fast),
                (gap_s, format!(" {}", lesson(calls, rng)), spread(18.0, wpm)),
            ]
        }
        "waits" => {
            let one = pick(calls, rng);
            let at = 1 + (rng.f64() * (one.len() - 1) as f64) as usize;
            vec![
                (0.0, format!("CQ TEST {}", &one[..at]), fast.clone()),
                (rng.range(1.6, 2.8), format!("{} 5NN", &one[at..]), fast),
            ]
        }
        _ => {
            let mut out = vec![(0.0, call(calls, rng), fast)];
            for _ in 0..1 + (rng.f64() * 2.0) as usize {
                let other = Fist::machine(rng.range(20.0, 36.0));
                let text = match (rng.f64() * 3.0) as u32 {
                    0 => format!(" 5NN {}", 1 + (rng.f64() * 40.0) as u32),
                    1 => " R TU".to_string(),
                    _ => format!(" {}", call(calls, rng)),
                };
                out.push((rng.range(1.6, 2.8), text, other));
            }
            out
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some([list, out, seed, clips]), only) = (args.first_chunk(), args.get(4)) else {
        return Err("gap_clips MASTER.SCP OUT SEED CLIPS [KIND]".into());
    };
    let (seed, clips): (u64, u64) = (seed.parse()?, clips.parse()?);
    let list = std::fs::read_to_string(list)?;
    let is_call = |l: &&str| {
        let digits = l.bytes().filter(u8::is_ascii_digit).count();
        l.len() > 3
            && digits > 0
            && digits < l.len()
            && l.bytes().all(|b| b.is_ascii_alphanumeric())
    };
    let calls: Vec<&str> = list.lines().map(str::trim).filter(is_call).collect();
    let mut kinds: Vec<(&str, u32)> = vec![("waits", 0), ("answer", 0)];
    for kind in ["spread", "learner", "later"] {
        kinds.extend([5, 8, 10, 13].map(|w| (kind, w)));
    }
    kinds.extend([8, 10, 12, 14, 16, 18, 20].map(|w| ("slow", w)));
    if only.is_some() {
        kinds.extend([5, 8, 10, 13].map(|w| ("joined", w)));
        kinds.extend([8, 10, 12, 14, 16, 18, 20].map(|w| ("plain", w)));
    }
    std::fs::create_dir_all(out)?;
    let mut index = std::fs::File::create(Path::new(out).join("clips.jsonl"))?;
    for (k, (kind, wpm)) in kinds.iter().enumerate() {
        if only.is_some_and(|o| o != kind) {
            continue;
        }
        for clip in 0..clips {
            let s = mix(mix(mix(seed) ^ k as u64) ^ clip);
            let mut rng = Rng::from_seed(s);
            let freq_hz = rng.range(450.0, 850.0);
            let (mut stations, mut at_s, mut sent) = (Vec::new(), LEAD_S, String::new());
            for (gap_s, text, fist) in texts(kind, f64::from(*wpm), &calls, &mut rng) {
                sent += &text;
                let text = text.trim().to_string();
                let tokens = cw_core::token::encode_lossy(&text);
                at_s += gap_s;
                let long_s = key_text(&tokens, &fist, &mut Rng::from_seed(0)).duration_s;
                let tx = TxParams::clean(
                    freq_hz
                        + if stations.is_empty() {
                            0.0
                        } else {
                            rng.range(-8.0, 8.0)
                        },
                );
                let fading = Fading::None;
                let station = Station {
                    text,
                    fist,
                    tx,
                    fading,
                };
                stations.push(QrmStation {
                    station,
                    rel_db: 0.0,
                    start_s: at_s,
                });
                at_s += long_s;
            }
            let primary = stations.remove(0).station;
            let scenario = Scenario {
                seed: s,
                lead_in_s: LEAD_S,
                lead_out_s: LEAD_S,
                min_content_s: at_s - LEAD_S,
                primary,
                callsigns: Vec::new(),
                // half of the clips are strong; the second opinion reads the weak ones. The network leaves out a space between two stations
                // only when they are weaker still
                snr_db: match (*kind, clip % 2) {
                    ("waits" | "answer", 0) => -6.0,
                    ("waits" | "answer", _) => -9.0,
                    (_, 0) => 10.0,
                    _ => -4.0,
                },
                qrm: stations,
                qrn: Vec::new(),
                carriers: Vec::new(),
                rx: RxParams::normalized(),
                tune_err_hz: 0.0,
                noise: Default::default(),
            };
            let name = format!("{kind}-{wpm}-{clip:03}");
            write_wav_i16(
                &Path::new(out).join(format!("{name}.wav")),
                &render(&scenario).0,
                FS,
            )?;
            let line = serde_json::json!({ "clip": name, "kind": format!("{kind}-{wpm}"), "sent": sent, "tone_hz": freq_hz });
            writeln!(index, "{line}")?;
        }
    }
    Ok(())
}
