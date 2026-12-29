#![allow(clippy::expect_used)]
//! What the callsigns of ordinary traffic (`databases/active-calls.txt`, T67.68) cost at the start: the engine of the program with the context and the
//! second opinion, and the callsign book of the cards, with the list and without it. Medians of ten in turns; the memory (Linux) of one engine
//! and the books that stay.
//!
//! `cargo run --release -p cw-engine --example active_calls_load`, once more with `memory` or `memory-without` after `--`.

use cw_engine::{
    ContextConfig, ContextProfile, DecoderKind, Engine, EngineConfig, Mode, SecondOpinion,
};
use cw_lang::{ActiveCalls, CallBook};
use std::path::Path;
use std::time::Instant;

fn config(list: bool) -> EngineConfig {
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
            in_parts: true,
            later_sound: false,
            one_station: true,
            foreign: None,
        }),
    };
    EngineConfig {
        decoder: DecoderKind::Neural {
            model_dir: "models/cw-v1-s-v7".into(),
        },
        mode: Mode::Single {
            target_hz: 600.0,
            capture_hz: 250.0,
        },
        rtty: None,
        sample_rate: 8000,
        afc: true,
        emit_spectrum: true,
        capture_features: false,
        context: Some(context),
    }
}

/// The engine and what the window keeps: the book, and with the list the joined one too (the areas Contest and DX have the first).
fn load(list: bool) -> (Engine, CallBook, Option<CallBook>) {
    let cfg = config(list);
    let c = cfg.context.as_ref().expect("a context");
    let book = CallBook::load(c.scp_path.as_ref().expect("a path")).expect("a book");
    let list = (c.active_path.as_ref()).map(|p| ActiveCalls::load(p).expect("a list"));
    let joined = list.map(|l| book.joined(&l));
    (Engine::new(cfg).expect("an engine"), book, joined)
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
    match std::env::args().nth(1).as_deref() {
        Some("memory") => return memory(true),
        Some("memory-without") => return memory(false),
        _ => {}
    }
    drop((load(true), load(false)));
    let mut ms = [Vec::new(), Vec::new()];
    for _ in 0..10 {
        for (list, v) in [false, true].into_iter().zip(&mut ms) {
            let from = Instant::now();
            let loaded = load(list);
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

fn memory(list: bool) {
    let loaded = load(list);
    println!("list {list}: {:.1} MB", resident_mb());
    drop(loaded);
}
