#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T52.4: the callsign book gives the callsign candidates of the RTTY receiver their marks (`Exact`), and nothing
//! else changes. Thresholds Z1 to Z4 are in `docs/QUESTIONS.md` (entry of 2026-12-15), written before the code.

use cw_engine::{
    CallCandidate, CallStatus, ContextConfig, ContextProfile, DecoderKind, Engine, EngineConfig,
    EngineEvent, EngineParts, Mode,
};
use cw_lang::CallBook;
use cw_rtty::RttyConfig;
use cw_sim::rtty::render;
use cw_sim::rtty_sets::{rtty_book, rtty_cells, rtty_clip, RttyCell, RttyCond, RttySet};
use cw_testkit::blocks;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

fn rtty_cfg(context: Option<ContextConfig>) -> EngineConfig {
    EngineConfig {
        sample_rate: 8000,
        mode: Mode::Single {
            target_hz: 600.0,
            capture_hz: 100.0,
        },
        decoder: DecoderKind::Classic,
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context,
        rtty: Some(RttyConfig::default()),
    }
}

/// The context of the program for RTTY: the path of the book and nothing that is read.
fn book_only(scp: PathBuf) -> ContextConfig {
    ContextConfig {
        cty_path: None,
        lm_path: PathBuf::new(),
        scp_path: Some(scp),
        active_path: None,
        lm_weight: 0.3,
        call_bonus: 2.0,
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
        second: None,
    }
}

fn run(mut e: Engine, audio: &[f32]) -> Vec<EngineEvent> {
    let mut ev = Vec::new();
    for b in blocks(audio) {
        e.push_audio(b, &mut ev);
    }
    e.finish(&mut ev);
    ev
}

/// All `Char` events, every field, as text.
fn chars_debug(ev: &[EngineEvent]) -> Vec<String> {
    ev.iter()
        .filter(|e| matches!(e, EngineEvent::Char { .. }))
        .map(|e| format!("{e:?}"))
        .collect()
}

/// The last state of every candidate, by id.
fn finals(ev: &[EngineEvent]) -> BTreeMap<u32, CallCandidate> {
    let mut m = BTreeMap::new();
    for e in ev {
        if let EngineEvent::CallCandidate(c) = e {
            m.insert(c.id, c.clone());
        }
    }
    m
}

/// A candidate without the three fields the book may change.
fn without_marks(c: &CallCandidate) -> String {
    let mut c = c.clone();
    c.status = CallStatus::Unknown;
    c.matches.clear();
    c.alts.clear();
    format!("{c:?}")
}

fn cells() -> Vec<RttyCell> {
    // awgn at 4 and 0 dB
    [9usize, 7]
        .iter()
        .map(|&i| RttyCell {
            set: RttySet::Contest,
            cond: RttyCond::Awgn,
            snr_idx: i,
        })
        .collect()
}

#[test]
fn the_book_marks_the_callsigns_of_the_set_and_changes_nothing_else() {
    let book_calls = rtty_book();
    let scp = cw_testkit::temp_dir().join(format!("cw-rtty-marks-{}.scp", std::process::id()));
    std::fs::write(&scp, format!("# test\n{}\n", book_calls.join("\n"))).unwrap();
    let book = CallBook::from_calls(book_calls.iter().cloned());

    let (mut z1_hit, mut z1_all) = (0u32, 0u32);
    let (mut z2_exact, mut z2_all) = (0u32, 0u32);
    let mut z3_bad = 0u32;
    let (mut z4_chars, mut z4_cands, mut clips) = (0u32, 0u32, 0u32);
    let mut called = 0u32;
    let mut tracked = 0u32;
    for set in [RttySet::Contest, RttySet::Oov, RttySet::Awgn] {
        for base in cells() {
            let cell = RttyCell { set, ..base };
            for k in 0..30 {
                let clip = rtty_clip(&cell, k, &book_calls);
                let (audio, _) = render(&clip.scenario).unwrap();
                let plain = run(Engine::new(rtty_cfg(None)).unwrap(), &audio);
                let with = run(
                    Engine::new(rtty_cfg(Some(book_only(scp.clone())))).unwrap(),
                    &audio,
                );
                clips += 1;
                if chars_debug(&plain) != chars_debug(&with) {
                    z4_chars += 1;
                }
                let (fp, fw) = (finals(&plain), finals(&with));
                let same = fp.len() == fw.len()
                    && fp.iter().all(|(id, c)| {
                        fw.get(id)
                            .is_some_and(|d| without_marks(c) == without_marks(d))
                    });
                if !same {
                    z4_cands += 1;
                }
                // without a book nothing is marked
                assert!(fp.values().all(|c| c.status == CallStatus::Unknown));
                for c in fw.values() {
                    if c.status == CallStatus::Exact && !book.contains(&c.text) {
                        z3_bad += 1;
                    }
                }
                for call in &clip.callsigns {
                    called += 1;
                    let got: Vec<_> = fw.values().filter(|c| &c.text == call).collect();
                    if !got.is_empty() {
                        tracked += 1;
                    }
                    for c in got {
                        match set {
                            RttySet::Contest => {
                                z1_all += 1;
                                z1_hit += u32::from(c.status == CallStatus::Exact);
                            }
                            RttySet::Oov => {
                                z2_all += 1;
                                z2_exact += u32::from(c.status == CallStatus::Exact);
                            }
                            RttySet::Awgn => {}
                        }
                    }
                }
            }
        }
    }
    std::fs::remove_file(&scp).ok();
    println!(
        "T52.4 Z1 {z1_hit}/{z1_all} Exact (contest); Z2 {z2_exact}/{z2_all} Exact (oov); Z3 {z3_bad} marks outside the book; \
         Z4 {z4_chars} clips with other Char events, {z4_cands} clips with other candidates, of {clips}; \
         callsigns of the clips given as a candidate: {tracked}/{called}"
    );
    assert!(z1_all > 0, "the set must give candidates");
    assert!(z1_hit * 100 >= z1_all * 99, "Z1 {z1_hit}/{z1_all}");
    assert_eq!(z2_exact, 0, "Z2");
    assert_eq!(z3_bad, 0, "Z3");
    assert_eq!(z4_chars, 0, "Z4 Char events");
    assert_eq!(z4_cands, 0, "Z4 candidates");
}

#[test]
fn a_book_that_cannot_be_read_gives_no_marks_and_no_error() {
    let cell = rtty_cells(RttySet::Contest)[9];
    let book_calls = rtty_book();
    let clip = rtty_clip(&cell, 0, &book_calls);
    let (audio, _) = render(&clip.scenario).unwrap();
    let missing = cw_testkit::temp_dir().join("cw-rtty-marks-no-such-book.scp");
    let ev = run(
        Engine::new(rtty_cfg(Some(book_only(missing)))).unwrap(),
        &audio,
    );
    assert!(!finals(&ev).is_empty());
    assert!(finals(&ev)
        .values()
        .all(|c| c.status == CallStatus::Unknown));
    assert!(!ev.iter().any(|e| matches!(e, EngineEvent::Error(_))));
}

#[test]
fn a_book_given_as_parts_marks_the_candidates_too() {
    // the way of the web build: no file, the loaded book in the parts
    let cell = rtty_cells(RttySet::Contest)[9];
    let book_calls = rtty_book();
    let clip = rtty_clip(&cell, 0, &book_calls);
    let (audio, _) = render(&clip.scenario).unwrap();
    let parts = EngineParts {
        book: Some(Arc::new(CallBook::from_calls(book_calls.iter().cloned()))),
        ..EngineParts::default()
    };
    let ev = run(Engine::with_parts(rtty_cfg(None), parts).unwrap(), &audio);
    let f = finals(&ev);
    assert!(
        f.values().any(|c| c.status == CallStatus::Exact),
        "{:?}",
        f.values().map(|c| &c.text).collect::<Vec<_>>()
    );
}

#[test]
fn set_receiver_rebuilds_once_with_the_receiver_and_its_context() {
    use cw_engine::{Command, Worker};
    struct Silence(usize);
    impl cw_engine::AudioSource for Silence {
        fn read(&mut self, buf: &mut [f32]) -> usize {
            let n = buf.len().min(self.0);
            buf[..n].fill(0.0);
            self.0 -= n;
            std::thread::sleep(std::time::Duration::from_millis(1));
            n
        }
        fn is_finished(&self) -> bool {
            self.0 == 0
        }

        fn take_discontinuity(&mut self) -> bool {
            false
        }

        fn take_hole(&mut self) -> Option<f64> {
            None
        }
    }
    let missing = cw_testkit::temp_dir().join("cw-rtty-marks-worker-no-such-book.scp");
    let (worker, events) = Worker::spawn(rtty_cfg(None), Box::new(Silence(80_000))).unwrap();
    let centre = 1800.0;
    worker.send(Command::SetReceiver(
        Some(RttyConfig {
            center_hz: centre,
            ..RttyConfig::default()
        }),
        Some(book_only(missing.clone())),
    ));
    // a step of the tuning: the same context, the channel moves on the same engine
    let next = centre + 5.0;
    worker.send(Command::SetReceiver(
        Some(RttyConfig {
            center_hz: next,
            ..RttyConfig::default()
        }),
        Some(book_only(missing)),
    ));
    let mut opened = Vec::new();
    let mut errors = 0;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while std::time::Instant::now() < deadline {
        match events.recv_timeout(std::time::Duration::from_millis(50)) {
            Ok(EngineEvent::ChannelOpened { freq_hz, .. }) => opened.push(freq_hz),
            Ok(EngineEvent::Error(_)) => errors += 1,
            Ok(_) => {}
            Err(_) => {
                if opened.len() >= 3 {
                    break;
                }
            }
        }
    }
    worker.send(Command::Stop);
    assert_eq!(opened[opened.len() - 2..], [centre, next]);
    assert_eq!(errors, 0);
}
