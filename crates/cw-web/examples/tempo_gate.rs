//! Tempo gate of T38.6 (decision entry of 2026-12-02): one contest scene per clip, run
//! through a web `Session` (fixed mode, contest workspace, as the scene test `fixed_seconds_scene.rs`).
//! The clip is a contest run of `DL1ABC` (CQ TEST, three exchanges with two other stations, gaps of
//! 3.2-3.5 s). The clip passes when the card's run station is `DL1ABC`. The word feed of
//! `cw_lang::wordfeed` is replicated as in `word_diag` and gives two diagnostic counts: a split of
//! the callsign into words (`DL|1ABC`, `DL1AB|C`) and the bare word `1ABC`.
//!
//! Seeds: the development family (`DEV_FIRST_SEED`, tuning) and the verification family
//! (`VERIFY_FIRST_SEED`, one measurement at the end) are constants of this file and never meet.
//!
//! `cargo run --release -p cw-web --example tempo_gate -- <model dir> <neural|classic> <wpm> <machine|hand> <dev|verify> <snr dB> [<wav dir>]`
//! With a wav dir, every clip is also written there as 8 kHz 16-bit mono (`w<wpm>-<key>-s<seed>.wav`,
//! existing files are kept), for the offline replay of the word feed (`word_trace`).
//! Output: one line per clip, `CLIP seed=<n> run=<card run call or -> runok=<0|1> whole=<n> split=<n>
//! bare1abc=<n> rawcall=<0|1>` (`whole`, `split`, `bare1abc`: occurrences in the word feed).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::decoder::DecodedChar;
use cw_core::rng::Rng;
use cw_core::token::{encode, SPACE};
use cw_lang::wordfeed::ChannelWords;
use cw_sim::dist::sample_fist;
use cw_sim::fading::Fading;
use cw_sim::keying::{Fist, FistKind};
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::textgen::gen_callsign;
use cw_sim::tx::TxParams;
use cw_web::{parse_config, Assets, Session};
use std::path::{Path, PathBuf};

/// First seed of the development clips (tuning of the threshold). Clips per cell: [`CLIPS`].
pub const DEV_FIRST_SEED: u64 = 1000;
/// First seed of the verification clips (one measurement at the end, never tuned on).
pub const VERIFY_FIRST_SEED: u64 = 2000;
/// Clips per cell and per set.
pub const CLIPS: u64 = 50;
/// The two seed families do not meet.
const _: () = assert!(DEV_FIRST_SEED + CLIPS <= VERIFY_FIRST_SEED);

/// The run station the clips are about.
const CALL: &str = "DL1ABC";
/// The contest CQ of the run station (as in the demo scene).
const CQ: &str = "CQ TEST DL1ABC TEST";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rx() -> RxParams {
    RxParams {
        filter: None,
        agc: None,
        out_rms_dbfs: Some(-20.0),
    }
}

/// One transmission of a clip: its text, the silence after it (seconds).
fn plan(rng: &mut Rng) -> Vec<(String, f64)> {
    let a = gen_callsign(rng);
    let b = gen_callsign(rng);
    let texts = [
        CQ.to_string(),
        a.clone(),
        format!("{a} 5NN 14"),
        "R 5NN 15 TU".to_string(),
        CQ.to_string(),
        b.clone(),
        format!("{b} 5NN 15"),
        "TU 5NN 15".to_string(),
        CQ.to_string(),
    ];
    texts
        .into_iter()
        .map(|t| {
            let gap = rng.range(3.2, 3.5);
            (t, gap)
        })
        .collect()
}

/// The clip as 8 kHz samples: five seconds of noise, then each transmission with its gap. The
/// operator (`fist`) is the same for the whole clip; every transmission has its own seed.
fn clip_audio(seed: u64, fist: &Fist, texts: &[(String, f64)], snr_db: f64) -> Vec<f32> {
    let mut out = Vec::new();
    let mut scenes = vec![Scenario {
        seed: seed * 100,
        lead_in_s: 0.0,
        lead_out_s: 0.0,
        min_content_s: 5.0,
        primary: Station {
            text: String::new(),
            fist: fist.clone(),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: Vec::new(),
        snr_db,
        qrm: Vec::new(),
        qrn: Vec::new(),
        carriers: Vec::new(),
        rx: rx(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    }];
    for (i, (text, gap)) in texts.iter().enumerate() {
        scenes.push(Scenario {
            seed: seed * 100 + 1 + i as u64,
            lead_in_s: 0.0,
            lead_out_s: *gap,
            min_content_s: 0.0,
            primary: Station {
                text: text.clone(),
                fist: fist.clone(),
                tx: TxParams::clean(600.0),
                fading: Fading::None,
            },
            callsigns: Vec::new(),
            snr_db,
            qrm: Vec::new(),
            qrn: Vec::new(),
            carriers: Vec::new(),
            rx: rx(),
            tune_err_hz: 0.0,
            noise: Default::default(),
        });
    }
    for sc in &scenes {
        let (samples, _) = render(sc);
        out.extend(samples);
    }
    out.iter().flat_map(|&x| [x; 6]).collect()
}

/// 8 kHz 16-bit mono WAV (as `web_clips.rs`).
fn write_wav(path: &Path, samples: &[f32]) {
    let n = samples.len() as u32;
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend((36 + 2 * n).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(8000u32.to_le_bytes());
    b.extend(16_000u32.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend((2 * n).to_le_bytes());
    for &x in samples {
        b.extend(((x.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

/// The word feed as the page sees it (the same replication as `word_diag`).
#[derive(Default)]
struct Feed {
    feed: ChannelWords,
    raw: String,
    words: Vec<String>,
}

impl Feed {
    /// Takes the events JSON of one block (`now`: stream time at its end).
    fn events(&mut self, ev: &str) {
        let v: serde_json::Value = serde_json::from_str(ev).unwrap();
        for e in v.as_array().unwrap() {
            match e["type"].as_str() {
                Some("char") => {
                    let ch = e["channel"].as_u64().unwrap() as u32;
                    let text = e["text"].as_str().unwrap();
                    self.raw.push_str(text);
                    let tok = if text == " " {
                        SPACE
                    } else {
                        encode(text).unwrap()[0]
                    };
                    let conf = e["conf"].as_f64().unwrap() as f32;
                    let c = DecodedChar::new(tok, e["time_s"].as_f64().unwrap(), conf);
                    let done = self.feed.push(ch, &c);
                    self.words.extend(done.into_iter().map(|w| w.text));
                }
                Some("closed") => {
                    let ch = e["channel"].as_u64().unwrap() as u32;
                    let w = self.feed.end_channel(ch);
                    self.words.extend(w.map(|w| w.text));
                }
                _ => {}
            }
        }
    }
}

/// Occurrences of the run callsign in the word feed as one word (`whole`), as pieces of
/// consecutive words (`split`: `DL` `1ABC`, `DL1AB` `C`), and of the bare word `1ABC`.
#[derive(Default, Debug, PartialEq)]
struct Occurrences {
    whole: usize,
    split: usize,
    bare_1abc: usize,
}

fn occurrences(words: &[String]) -> Occurrences {
    let mut o = Occurrences {
        bare_1abc: words.iter().filter(|w| *w == "1ABC").count(),
        whole: words.iter().filter(|w| *w == CALL).count(),
        split: 0,
    };
    for i in 0..words.len() {
        let mut acc = String::new();
        for (j, w) in words[i..].iter().enumerate() {
            acc.push_str(w);
            if acc.len() > CALL.len() || !CALL.starts_with(&acc) {
                break;
            }
            if acc == CALL {
                if j > 0 {
                    o.split += 1;
                }
                break;
            }
        }
    }
    o
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() != 7 && a.len() != 8 {
        panic!("usage: tempo_gate <model dir> <neural|classic> <wpm> <machine|hand> <dev|verify> <snr dB> [<wav dir>]");
    }
    let wav_dir = a.get(7).map(PathBuf::from);
    let model = Path::new(&a[1]);
    let decoder = match a[2].as_str() {
        d @ ("neural" | "classic") => d,
        other => panic!("decoder: neural or classic, not {other}"),
    };
    let wpm: f64 = a[3].parse().unwrap();
    let hand = match a[4].as_str() {
        "machine" => false,
        "hand" => true,
        other => panic!("key: machine or hand, not {other}"),
    };
    let first = match a[5].as_str() {
        "dev" => DEV_FIRST_SEED,
        "verify" => VERIFY_FIRST_SEED,
        other => panic!("set: dev or verify, not {other}"),
    };
    let snr_db: f64 = a[6].parse().unwrap();

    let assets = Assets {
        model_meta: std::fs::read_to_string(model.join("model.json")).unwrap(),
        model_stream: std::fs::read(model.join("model-stream.onnx")).unwrap(),
        cty: Some(std::fs::read_to_string(root().join("databases/cty.dat")).unwrap()),
        lm_json: Some(std::fs::read_to_string(root().join("models/lm-v1.json")).unwrap()),
        ..Default::default()
    };
    let config = format!(
        r#"{{"mode":"fixed","anchor_unix_s":1700000000,"workspace":"contest","exchange":"RstZone","decoder":"{decoder}"}}"#
    );

    for seed in first..first + CLIPS {
        let mut rng = Rng::from_seed(seed);
        let fist = if hand {
            sample_fist(FistKind::Paddle, wpm, &mut rng)
        } else {
            Fist::machine(wpm)
        };
        let texts = plan(&mut rng);
        let audio = clip_audio(seed, &fist, &texts, snr_db);
        if let Some(dir) = &wav_dir {
            let path = dir.join(format!("w{}-{}-s{seed}.wav", a[3], a[4]));
            if !path.exists() {
                // every sample is repeated six times (8 kHz to 48 kHz): the 8 kHz samples are every sixth
                let base: Vec<f32> = audio.iter().step_by(6).copied().collect();
                write_wav(&path, &base);
            }
        }

        let mut s = Session::new(&parse_config(&config).unwrap(), &assets).unwrap();
        let mut st = Feed::default();
        let mut last_cards = String::new();
        let mut next_tick = 0.5;
        for b in audio.chunks(2048) {
            let ev = s.push_audio(b);
            let now = s.stream_time_s();
            st.events(ev.trim());
            for c in s.channels() {
                st.feed.set_key_silence(c.channel, c.key_silence_s);
            }
            while next_tick <= now {
                for (_channel, w) in st.feed.tick(next_tick) {
                    st.words.push(w.text);
                }
                next_tick += 0.5;
            }
            if let Some(c) = s.take_cards() {
                last_cards = c;
            }
        }
        let ev = s.finish();
        st.events(ev.trim());
        if let Some(c) = s.take_cards() {
            last_cards = c;
        }

        let v: serde_json::Value = serde_json::from_str(&last_cards).unwrap();
        let run = v["exchange"]["run"]["call"].as_str().unwrap_or("-");
        let o = occurrences(&st.words);
        println!(
            "CLIP seed={seed} run={run} runok={} whole={} split={} bare1abc={} rawcall={}",
            u8::from(run == CALL),
            o.whole,
            o.split,
            o.bare_1abc,
            u8::from(st.raw.contains(CALL)),
        );
    }
}
