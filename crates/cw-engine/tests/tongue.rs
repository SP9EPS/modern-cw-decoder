#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The language of a conversation in the engine (T74.5, SPEC §35, "Język rozmowy"): signals of a hand from cw_sim::render, read with the models of the program.

use cw_core::rng::Rng;
use cw_engine::{
    ContextConfig, DecoderKind, Engine, EngineConfig, EngineError, EngineEvent, Mode,
    SecondOpinion, FOREIGN_LM_FILE,
};
use cw_sim::dist::sample_fist;
use cw_sim::fading::Fading;
use cw_sim::keying::FistKind;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use std::path::{Path, PathBuf};

const POLISH: &str =
    "DZIEN DOBRY = DZIEKUJE ZA ZAWOLANIE = POGODA U MNIE BARDZO LADNA ALE WIECZOREM MA PADAC DESZCZ";
const ENGLISH: &str =
    "THANKS FOR THE CALL = THE WEATHER HERE IS VERY NICE BUT IT WILL RAIN IN THE EVENING";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `text` keyed by hand at about 22 WPM, 2 s of noise before it and 3 s after it.
fn sound(text: &str, seed: u64) -> Vec<f32> {
    let sc = Scenario {
        seed,
        lead_in_s: 2.0,
        lead_out_s: 3.0,
        min_content_s: 0.0,
        primary: Station {
            text: text.into(),
            fist: sample_fist(FistKind::Straight, 22.0, &mut Rng::from_seed(seed)),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db: 3.0,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    render(&sc).0
}

/// The settings of a conversation, with the model of the foreign ones or without it.
fn config(foreign: Option<PathBuf>) -> EngineConfig {
    let models = root().join("models");
    let list = |name: &str| Some(root().join("databases").join(name));
    let base = ContextConfig {
        cty_path: None,
        lm_path: models.join("lm-v1.json"),
        scp_path: None,
        active_path: None,
        lm_weight: 0.1,
        call_bonus: 4.0,
        profile: cw_engine::ContextProfile::General,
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
            lm_path: models.join(cw_engine::SECOND_LM_FILE),
            at_once: 0,
            talk: false,
            in_parts: true,
            later_sound: false,
            one_station: true,
            foreign,
        }),
    };
    let lm = models.join(cw_engine::ROLLING_LM_FILE);
    let (words, abbrev) = (list("scowl-60.txt"), list("cw-abbrev.txt"));
    EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder: DecoderKind::Neural {
            model_dir: models.join("cw-v1-s-v7"),
        },
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: Some(cw_engine::rolling_context(base, lm, words, abbrev)),
    }
}

fn model() -> Option<PathBuf> {
    Some(root().join("models").join(FOREIGN_LM_FILE))
}

/// Pushes the sound in blocks of `size` samples; `waits` = the readings of a block are over before the next one.
fn push(e: &mut Engine, audio: &[f32], size: usize, waits: bool, ev: &mut Vec<EngineEvent>) {
    for b in audio.chunks(size) {
        e.push_audio(b, ev);
        if waits {
            e.settle_context(ev);
        }
    }
}

/// The final text of what was sent.
fn text(ev: &[EngineEvent]) -> String {
    let chars = ev.iter().filter_map(|e| match e {
        EngineEvent::FinalText { chars, .. } => Some(chars.iter().map(|c| c.token)),
        _ => None,
    });
    cw_core::token::decode(&chars.flatten().collect::<Vec<_>>())
}

/// The final text of these transmissions, one after another, and how many foreign readings there were after each.
fn conversation(cfg: EngineConfig, overs: &[&str]) -> (String, Vec<u64>) {
    let mut e = Engine::new(cfg).unwrap();
    let mut ev = Vec::new();
    let mut made = Vec::new();
    for (i, over) in overs.iter().enumerate() {
        push(&mut e, &sound(over, 7 + i as u64), 1024, true, &mut ev);
        made.push(e.foreign_readings());
    }
    e.finish(&mut ev);
    (text(&ev), made)
}

#[test]
fn a_conversation_may_change_its_language_in_both_directions() {
    let (_, made) = conversation(
        config(model()),
        &[ENGLISH, POLISH, POLISH, ENGLISH, ENGLISH, POLISH],
    );
    let new: Vec<u64> = made
        .iter()
        .scan(0, |had, n| Some(n - std::mem::replace(had, *n)))
        .collect();
    assert_eq!(new[0], 0, "nobody has spoken another language: {new:?}");
    assert!(new[1] > 0 && new[2] >= new[1], "{new:?}");
    // the first English one may begin as a foreign one, the next one does not
    assert!(new[3] < new[2] && new[4] == 0, "{new:?}");
    assert!(new[5] > 0, "{new:?}");
}

#[test]
fn without_the_model_and_in_english_nothing_changes() {
    for (overs, same) in [([ENGLISH, ENGLISH], true), ([POLISH, POLISH], false)] {
        let (had, none) = conversation(config(None), &overs);
        let (has, _) = conversation(config(model()), &overs);
        assert_eq!(none, [0, 0]);
        assert_eq!(had == has, same, "{had}\n{has}");
    }
}

#[test]
fn a_cut_and_a_long_silence_forget_the_language() {
    let mut e = Engine::new(config(model())).unwrap();
    let mut ev = Vec::new();
    let mut readings = |e: &mut Engine, audio: &[f32]| {
        let had = e.foreign_readings();
        push(e, audio, 1024, true, &mut ev);
        e.foreign_readings() - had
    };
    assert!(readings(&mut e, &sound(POLISH, 7)) > 0);
    // the station goes on: its first words are read as foreign ones, although they do not tell the language
    let short = "R R 73 = HI HI";
    assert!(readings(&mut e, &sound(short, 8)) > 0);
    e.cut_sound();
    assert_eq!(readings(&mut e, &sound(short, 8)), 0);
    assert!(readings(&mut e, &sound(POLISH, 7)) > 0);
    let mut rng = Rng::from_seed(5);
    let noise: Vec<f32> = (0..130 * 8000)
        .map(|_| 0.02 * rng.normal() as f32)
        .collect();
    readings(&mut e, &noise);
    assert_eq!(readings(&mut e, &sound(short, 8)), 0);
}

#[test]
fn the_text_does_not_depend_on_the_size_of_the_blocks() {
    let audio = [sound(POLISH, 7), sound(ENGLISH, 8)].concat();
    let read = |size, waits| {
        let mut e = Engine::new(config(model())).unwrap();
        let mut ev = Vec::new();
        push(&mut e, &audio, size, waits, &mut ev);
        e.settle_context(&mut ev);
        e.finish(&mut ev);
        (text(&ev), e.foreign_readings())
    };
    let one = read(1024, true);
    assert!(one.1 > 0);
    assert_eq!(read(400, true), one);
}

#[test]
fn a_missing_or_broken_model_is_named_when_it_was_asked_for() {
    let broken = std::env::temp_dir().join(format!("cw-foreign-{}.json", std::process::id()));
    std::fs::write(&broken, "{}").unwrap();
    for path in ["no/such/foreign.json".into(), broken.clone()] {
        let Some(EngineError::Context(m)) = Engine::new(config(Some(path.clone()))).err() else {
            panic!("it was loaded");
        };
        assert!(m.contains(&path.display().to_string()), "{m}");
        // it is of no use where nobody has a language: nothing is loaded
        let mut plain = config(Some(path));
        let second = plain.context.as_mut().unwrap().second.as_mut().unwrap();
        second.in_parts = false;
        assert!(Engine::new(plain).is_ok());
    }
    std::fs::remove_file(broken).unwrap();
}
