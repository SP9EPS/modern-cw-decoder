#![allow(clippy::expect_used)]
//! What the callsigns of ordinary traffic (`databases/active-calls.txt`, T67.68) cost at the start: the engine of the program with the context and the
//! second opinion, and the callsign book of the cards, with the list and without it. Medians of ten in turns; the memory (Linux) of one engine
//! and the books that stay.
//! With `all` it is the engine of the mode "All", with `band` the context that the mode "Band" loads for its tracks (T67.71).
//!
//! `cargo run --release -p cw-engine --example active_calls_load`, once more with `memory` or `memory-without` after `--`; `all` or `band`
//! after that, or alone, picks the case.

use cw_engine::{
    load_context_parts, ContextConfig, ContextProfile, DecoderKind, Engine, EngineConfig, Mode,
    SecondOpinion,
};
use cw_lang::{ActiveCalls, CallBook};
use std::any::Any;
use std::path::Path;
use std::time::Instant;

/// What is loaded: one station, the mode "All" or the mode "Band".
#[derive(Clone, Copy, PartialEq)]
enum Case {
    One,
    All,
    Band,
}

fn config(list: bool, case: Case) -> EngineConfig {
    let lm = "models/lm-v1.json";
    let context = ContextConfig {
        lm_path: lm.into(),
        scp_path: Some("databases/MASTER.SCP".into()),
        active_path: list.then(|| "databases/active-calls.txt".into()),
        cty_path: Some("databases/cty.dat".into()),
        lm_weight: 0.1,
        call_bonus: 4.0,
        profile: ContextProfile::General,
        length_bonus: 0.0,
        beam: cw_engine::DEFAULT_BEAM,
        n_best: cw_engine::DEFAULT_N_BEST,
        lm_mode: false,
        memory: false,
        rolling: false,
        words_path: None,
        abbrev_path: None,
        word_bonus: 0.0,
        word_letter_bonus: 0.0,
        second: Some(SecondOpinion {
            lm_path: lm.into(),
            at_once: 0,
            talk: false,
            in_parts: case != Case::Band,
            later_sound: false,
            one_station: case != Case::Band,
            foreign: None,
        }),
    };
    EngineConfig {
        decoder: DecoderKind::Neural {
            model_dir: "models/cw-v1-s-v7".into(),
        },
        mode: match case {
            Case::One => Mode::Single {
                target_hz: 600.0,
                capture_hz: 250.0,
            },
            // the default of the program's "most signals at once"
            _ => Mode::Multi { max_channels: 16 },
        },
        rtty: None,
        sample_rate: 8000,
        afc: true,
        emit_spectrum: true,
        capture_features: false,
        context: Some(context),
    }
}

/// The engine (of a band: the context of its tracks) and what the window keeps: the book, and with the list the joined one too (the areas
/// Contest and DX have the first).
fn load(list: bool, case: Case) -> (Box<dyn Any>, CallBook, Option<CallBook>) {
    let cfg = config(list, case);
    let c = cfg.context.as_ref().expect("a context");
    let book = CallBook::load(c.scp_path.as_ref().expect("a path")).expect("a book");
    let list = (c.active_path.as_ref()).map(|p| ActiveCalls::load(p).expect("a list"));
    let joined = list.map(|l| book.joined(&l));
    let decoder: Box<dyn Any> = match case {
        Case::Band => Box::new(load_context_parts(c).expect("a context")),
        _ => Box::new(Engine::new(cfg).expect("an engine")),
    };
    (decoder, book, joined)
}

fn resident_mb() -> f64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kb = s.lines().find_map(|l| l.strip_prefix("VmRSS:"));
    kb.and_then(|k| k.trim().trim_end_matches(" kB").parse::<f64>().ok())
        .unwrap_or(0.0)
        / 1024.0
}

fn main() {
    assert!(Path::new("databases/active-calls.txt").is_file());
    let has = |a: &str| std::env::args().skip(1).any(|x| x == a);
    let case = match (has("all"), has("band")) {
        (true, _) => Case::All,
        (_, true) => Case::Band,
        _ => Case::One,
    };
    if has("memory") || has("memory-without") {
        return memory(has("memory"), case);
    }
    drop((load(true, case), load(false, case)));
    let mut ms = [Vec::new(), Vec::new()];
    for _ in 0..10 {
        for (list, v) in [false, true].into_iter().zip(&mut ms) {
            let from = Instant::now();
            let loaded = load(list, case);
            v.push(from.elapsed().as_secs_f64() * 1e3);
            drop(loaded);
        }
    }
    let [without, with] = ms.map(|mut v| {
        v.sort_by(f64::total_cmp);
        (v[4] + v[5]) / 2.0
    });
    println!(
        "without {without:.1} ms, with {with:.1} ms, {:+.1} ms",
        with - without
    );
}

fn memory(list: bool, case: Case) {
    let loaded = load(list, case);
    println!("list {list}: {:.1} MB", resident_mb());
    drop(loaded);
}
