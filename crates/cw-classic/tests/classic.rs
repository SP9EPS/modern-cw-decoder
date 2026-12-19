#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Integration tests: cw_sim::render -> cw_dsp::Channel -> ClassicDecoder (T3.2).

use cw_classic::decoder::ClassicDecoder;
use cw_core::decoder::{chars_to_string, ChannelDecoder, DecodedChar};
use cw_dsp::channel::Channel;
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Labels, Scenario, Station};
use cw_sim::tx::TxParams;

const TEXT: &str = "VVV VVV CQ TEST SP9ABC 5NN 14";
const WANT: &str = "CQ TEST SP9ABC 5NN 14";

fn scenario(text: &str, wpm: f64, snr_db: f64, seed: u64) -> Scenario {
    Scenario {
        seed,
        lead_in_s: 1.0,
        lead_out_s: 1.5,
        min_content_s: 0.0,
        primary: Station {
            text: text.into(),
            fist: Fist::machine(wpm),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    }
}

struct Result {
    chars: Vec<DecodedChar>,
    text: String,
    wpm: f32,
    labels: Labels,
}

fn decode(sc: &Scenario, channel_hz: f64) -> Result {
    let (audio, labels) = render(sc);
    let mut ch = Channel::new(channel_hz, false);
    let mut frames = Vec::new();
    ch.process(&audio, &mut frames);
    let mut dec = ClassicDecoder::new();
    let mut chars = Vec::new();
    for (i, f) in frames.iter().enumerate() {
        dec.push_frame(i as u64, f, &mut chars);
    }
    dec.flush(&mut chars);
    Result {
        text: chars_to_string(&chars),
        wpm: dec.wpm().unwrap(),
        chars,
        labels,
    }
}

#[test]
fn clean_speeds() {
    for wpm in [15.0, 20.0, 25.0, 30.0, 35.0] {
        let r = decode(&scenario(TEXT, wpm, 20.0, 1), 600.0);
        assert!(r.text.contains(WANT), "{wpm} WPM: {:?}", r.text);
        let ratio = f64::from(r.wpm) / wpm;
        assert!(
            (0.75..=1.25).contains(&ratio),
            "{wpm} WPM estimated {}",
            r.wpm
        );
    }
}

#[test]
fn detuned_channel() {
    let r = decode(&scenario(TEXT, 25.0, 20.0, 2), 610.0);
    assert!(r.text.contains(WANT), "{:?}", r.text);
}

#[test]
fn noise_only_emits_nothing() {
    for seed in 1..=3 {
        let mut sc = scenario("", 20.0, 0.0, seed);
        sc.min_content_s = 60.0;
        let r = decode(&sc, 600.0);
        assert!(r.chars.is_empty(), "seed {seed}: {:?}", r.text);
    }
}

#[test]
fn weak_signal_zero_db() {
    let r = decode(&scenario(TEXT, 25.0, 0.0, 4), 600.0);
    assert!(r.text.contains(WANT), "{:?}", r.text);
}

#[test]
fn paris_has_two_spaces() {
    let r = decode(&scenario("PARIS PARIS PARIS", 20.0, 20.0, 5), 600.0);
    // a trailing space after the last word (end of transmission) is not "between words"
    assert_eq!(r.text.trim_end(), "PARIS PARIS PARIS");
}

#[test]
fn char_times_match_labels() {
    let r = decode(&scenario(TEXT, 20.0, 20.0, 6), 600.0);
    let emitted: Vec<&DecodedChar> = r.chars.iter().filter(|c| c.token != 1).collect();
    let n = emitted.len().min(r.labels.chars.len());
    assert!(n >= 20);
    let mut checked = 0;
    for (e, l) in emitted.iter().zip(&r.labels.chars).take(n) {
        if e.token == l.token {
            assert!(
                (e.time_s - l.t_start).abs() <= 0.1,
                "{} vs {}",
                e.time_s,
                l.t_start
            );
            checked += 1;
        }
    }
    assert!(checked >= 20, "{checked}");
}

#[test]
fn works_as_boxed_decoder() {
    fn is_send<T: Send>(_: &T) {}
    let b: Box<dyn ChannelDecoder> = Box::new(ClassicDecoder::new());
    is_send(&b);
}

#[test]
fn char_times_never_decrease() {
    // clean text, weak noisy signal and hand keying: times (including spaces) stay monotone
    let mut hand = scenario(TEXT, 22.0, 3.0, 8);
    hand.primary.fist = cw_sim::dist::sample_fist(
        cw_sim::keying::FistKind::Straight,
        22.0,
        &mut cw_core::rng::Rng::from_seed(5),
    );
    for sc in [
        scenario("PARIS PARIS PARIS", 20.0, 20.0, 7),
        scenario(TEXT, 25.0, 0.0, 9),
        hand,
    ] {
        let r = decode(&sc, 600.0);
        for w in r.chars.windows(2) {
            assert!(
                w[1].time_s >= w[0].time_s,
                "{} then {}",
                w[0].time_s,
                w[1].time_s
            );
        }
    }
}
