#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The QSO phase and the roles on the output of the RTTY receiver (T52.3): clean RTTY audio of whole QSOs (`cw_sim::rtty`) goes
//! through the engine, its characters (with the line breaks) feed the automaton's card with the RTTY source, and the card ends in the
//! phase and with the roles of the text. The text-level measure is in `crates/cw-lang/tests/qsofsm_rtty.rs`; this test shows that the
//! characters the engine really gives (CR and LF as line breaks) are read the same way.

use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_lang::card::{AreaCall, Phase};
use cw_lang::exchange::ExchangeFormat;
use cw_lang::qso::{CardEngine, QsoBank};
use cw_lang::qsofsm::TextSource;
use cw_rtty::RttyConfig;
use cw_sim::rtty::{render, RttyScenario};
use cw_testkit::blocks;

fn cfg() -> EngineConfig {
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
        context: None,
        rtty: Some(RttyConfig::default()),
    }
}

/// Renders the lines as RTTY audio with a pause of 2 s after each and reads it with the engine; returns the card's phase, its run
/// station and its caller after the last pause.
fn read(
    lines: &[&str],
    format: ExchangeFormat,
    source: TextSource,
) -> (Phase, Option<String>, Option<String>) {
    let mut audio = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let mut sc = RttyScenario::clean(l, 700 + i as u64);
        sc.tx.crlf = true;
        sc.tx.lead_s = 0.4;
        sc.tx.tail_s = 0.4;
        audio.extend(render(&sc).unwrap().0);
        audio.extend(std::iter::repeat_n(0.0f32, 8000 * 2));
    }
    let mut e = Engine::new(cfg()).unwrap();
    let mut ev = Vec::new();
    for b in blocks(&audio) {
        e.push_audio(b, &mut ev);
    }
    e.finish(&mut ev);
    let mut bank = QsoBank::new(format, "SP9XYZ");
    bank.set_source(source);
    bank.set_engine(CardEngine::Automaton);
    let mut last = 0.0f64;
    for x in &ev {
        if let EngineEvent::Char { channel, ch } = x {
            bank.push(*channel, ch);
            last = last.max(ch.time_s);
        }
    }
    bank.tick(last + 3.0);
    let s = bank.shadow_state().unwrap();
    let call = |c: &AreaCall| match c {
        AreaCall::Known { call, .. } => Some(call.clone()),
        _ => None,
    };
    (s.phase, call(&s.run.call), call(&s.caller.call))
}

#[test]
fn a_contest_qso_from_the_rtty_engine_ends_closed_with_the_roles() {
    let lines = [
        "CQ TEST DL1ABC DL1ABC TEST",
        "S52AB",
        "S52AB 599 15 15 DL1ABC",
        "DL1ABC 599 14 14",
        "TU DL1ABC",
    ];
    let (phase, run, caller) = read(&lines, ExchangeFormat::RstZone, TextSource::Rtty);
    assert_eq!(phase, Phase::Closed);
    assert_eq!(run.as_deref(), Some("DL1ABC"));
    assert_eq!(caller.as_deref(), Some("S52AB"));
}

#[test]
fn a_ragchew_qso_from_the_rtty_engine_names_the_station_of_the_cq_and_closes() {
    let lines = [
        "RYRYRYRYRYRY RYRYRYRYRYRY",
        "CQ CQ DE DL1ABC DL1ABC K",
        "DL1ABC DE S52AB S52AB K",
        "S52AB DE DL1ABC TNX FER CALL UR RST 599 599 NAME HANS K",
        "DL1ABC DE S52AB R UR RST 579 579 NAME JOZE K",
        "S52AB DE DL1ABC QSL 73 SK",
        "DL1ABC DE S52AB 73 SK",
    ];
    let (phase, run, caller) = read(&lines, ExchangeFormat::RstAny, TextSource::Rtty);
    assert_eq!(phase, Phase::Closed);
    assert_eq!(run.as_deref(), Some("DL1ABC"));
    assert_eq!(caller.as_deref(), Some("S52AB"));
    // with the CW source the same characters do not close the QSO the same way (the CW rules are untouched)
    let (cw_phase, _, _) = read(&lines, ExchangeFormat::RstAny, TextSource::Cw);
    assert_ne!(cw_phase, Phase::Closed);
}
