#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Spots for the logger on the page (M41, T41.7c): the session makes the same spots as the program's feed and gives them as the JSON the
//! bridge takes.

use cw_core::decoder::DecodedChar;
use cw_core::token::{encode, SPACE};
use cw_engine::engine::ChannelInfo;
use cw_engine::EngineEvent;
use cw_web::{parse_config, Assets, Session};

const RADIO: &str = r#"{"freq_hz":7010000,"mode":"cw","display":"signal","pitch_hz":600}"#;

fn session() -> Session {
    Session::new(
        &parse_config(r#"{"mode":"multi","decoder":"classic"}"#).unwrap(),
        &Assets::default(),
    )
    .unwrap()
}

fn status(t: f64) -> EngineEvent {
    EngineEvent::Status {
        stream_time_s: t,
        channels: [1, 2]
            .iter()
            .map(|&c| ChannelInfo {
                channel: c,
                freq_hz: 700.0,
                wpm: Some(25.0),
                key_silence_s: None,
                snr_db: Some(15.0),
            })
            .collect(),
        recording_s: None,
        input_peak_dbfs: -30.0,
    }
}

fn chars(ch: u32, text: &str, t0: f64) -> Vec<EngineEvent> {
    text.chars()
        .enumerate()
        .map(|(i, c)| {
            let tok = if c == ' ' {
                SPACE
            } else {
                encode(&c.to_string()).unwrap()[0]
            };
            EngineEvent::Char {
                channel: ch,
                ch: DecodedChar::new(tok, t0 + 0.3 * i as f64, 0.95),
            }
        })
        .collect()
}

/// Two channels read `CQ TEST SP9ABC` one after the other; returns what `take_spots` gave after the scene.
fn scene(s: &mut Session) -> Option<serde_json::Value> {
    s.push_events(vec![status(10.0)], 10.0);
    for (ch, t0) in [(1, 10.0), (2, 30.0)] {
        s.push_events(chars(ch, "CQ TEST SP9ABC SP9ABC", t0), t0 + 8.0);
    }
    s.push_events(vec![status(60.0)], 60.0);
    s.take_spots().map(|j| serde_json::from_str(&j).unwrap())
}

#[test]
fn two_readings_give_one_spot_at_the_radio_frequency_in_the_bridges_form() {
    let mut s = session();
    s.set_spots(r#"{"node":"sp0xxx","start_unix":1795867200}"#)
        .unwrap();
    s.set_spots_radio(RADIO).unwrap();
    let v = scene(&mut s).expect("a spot");
    let a = v.as_array().unwrap();
    assert_eq!(a.len(), 1, "{v}");
    assert_eq!(a[0]["call"], "SP9ABC");
    // tone 700 Hz at pitch 600 Hz on 7010.000: the signal is on 7010.100
    assert!(
        (a[0]["freq_hz"].as_f64().unwrap() - 7_010_100.0).abs() < 1.0,
        "{v}"
    );
    assert_eq!(a[0]["cq"], true);
    assert!(a[0]["snr_db"].is_number() && a[0]["wpm"].is_number());
    assert!(s.take_spots().is_none(), "taken once");
}

#[test]
fn nothing_without_the_feed_or_without_a_radio_frequency() {
    let mut off = session();
    off.set_spots_radio(RADIO).unwrap();
    assert!(scene(&mut off).is_none(), "the feed is off");
    let mut no_radio = session();
    no_radio
        .set_spots(r#"{"node":"SP0XXX","start_unix":0}"#)
        .unwrap();
    assert!(scene(&mut no_radio).is_none(), "no radio");
    no_radio.set_spots_radio(RADIO).unwrap();
    no_radio.set_spots_radio("null").unwrap();
    assert!(scene(&mut no_radio).is_none(), "radio taken away");
}

#[test]
fn the_operators_own_transmission_and_own_callsign_give_no_spot() {
    let mut s = session();
    s.set_spots(r#"{"node":"SP0XXX","start_unix":0}"#).unwrap();
    s.set_spots_radio(RADIO).unwrap();
    s.push_events(vec![status(5.0)], 5.0);
    s.set_transmitting(true);
    assert!(scene(&mut s).is_none(), "own transmission");
    let mut own = session();
    own.set_spots(r#"{"node":"SP9ABC","start_unix":0}"#)
        .unwrap();
    own.set_spots_radio(RADIO).unwrap();
    assert!(scene(&mut own).is_none(), "the own call is no spot");
}

#[test]
fn bad_input_is_refused_and_off_stops_the_feed() {
    let mut s = session();
    for bad in [
        r#"{"node":"X","start_unix":0}"#,
        r#"{"node":"SP0XXX","start_unix":-1}"#,
        r#"{"node":"SP0XXX"}"#,
        r#"{"node":"SP0XXX","start_unix":0,"extra":1}"#,
        "nonsense",
    ] {
        assert!(s.set_spots(bad).is_err(), "{bad}");
    }
    s.set_spots(r#"{"node":"SP0XXX","start_unix":0}"#).unwrap();
    for bad in [
        r#"{"freq_hz":-1,"mode":"cw","display":"signal","pitch_hz":600}"#,
        r#"{"freq_hz":7010000,"mode":"cw","display":"x","pitch_hz":600}"#,
        r#"{"freq_hz":7010000,"mode":"cw","display":"signal","pitch_hz":1e9}"#,
        "[]",
    ] {
        assert!(s.set_spots_radio(bad).is_err(), "{bad}");
    }
    s.set_spots_radio(RADIO).unwrap();
    s.set_spots("null").unwrap();
    assert!(scene(&mut s).is_none(), "switched off");
}

#[test]
fn a_new_callsign_starts_a_new_feed_and_a_retune_ends_open_transmissions() {
    let mut s = session();
    s.set_spots(r#"{"node":"SP0XXX","start_unix":0}"#).unwrap();
    s.set_spots_radio(RADIO).unwrap();
    s.push_events(vec![status(10.0)], 10.0);
    s.push_events(chars(1, "CQ TEST SP9ABC SP9ABC", 10.0), 18.0);
    // the callsign changes in the middle of the scene: the feed starts over, what was read before it is forgotten
    s.set_spots(r#"{"node":"SP0YYY","start_unix":0}"#).unwrap();
    s.set_spots_radio(RADIO).unwrap();
    s.push_events(chars(2, "CQ TEST SP9ABC SP9ABC", 30.0), 38.0);
    s.push_events(vec![status(60.0)], 60.0);
    assert!(s.take_spots().is_none(), "one reading is not a spot");
    // a retune by more than 50 Hz between the two readings: no spot from the pair
    let mut s = session();
    s.set_spots(r#"{"node":"SP0XXX","start_unix":0}"#).unwrap();
    s.set_spots_radio(RADIO).unwrap();
    s.push_events(vec![status(10.0)], 10.0);
    s.push_events(chars(1, "CQ TEST SP9ABC SP9ABC", 10.0), 18.0);
    s.set_spots_radio(r#"{"freq_hz":7020000,"mode":"cw","display":"signal","pitch_hz":600}"#)
        .unwrap();
    s.push_events(vec![status(25.0)], 25.0);
    s.push_events(chars(2, "CQ TEST SP9ABC SP9ABC", 30.0), 38.0);
    s.push_events(vec![status(60.0)], 60.0);
    assert!(
        s.take_spots().is_none(),
        "the two readings are on different frequencies"
    );
}

#[test]
fn an_rtty_session_makes_no_spots() {
    let mut s = Session::new(
        &parse_config(r#"{"decoder":"rtty","freq_hz":2210}"#).unwrap(),
        &Assets::default(),
    )
    .unwrap();
    s.set_spots(r#"{"node":"SP0XXX","start_unix":0}"#).unwrap();
    s.set_spots_radio(RADIO).unwrap();
    assert!(scene(&mut s).is_none());
}

/// The sound of overs `(text, wpm, tone, start)` at 8 kHz, with a little noise.
fn sound(overs: &[(&str, f64, f64, f64)], seconds: f64) -> Vec<f32> {
    use cw_core::rng::Rng;
    let mut rng = Rng::from_seed(6742);
    let mut out: Vec<f32> = (0..(seconds * 8000.0) as usize)
        .map(|_| 0.003 * rng.normal() as f32)
        .collect();
    for &(text, wpm, tone, at_s) in overs {
        let keyed = cw_sim::keying::key_text(
            &encode(text).unwrap(),
            &cw_sim::keying::Fist::machine(wpm),
            &mut Rng::from_seed(0),
        );
        for m in &keyed.marks {
            let from = ((at_s + m.t_on) * 8000.0) as usize;
            let to = ((at_s + m.t_off) * 8000.0) as usize;
            for (i, x) in out.iter_mut().enumerate().take(to).skip(from) {
                let edge = ((i - from).min(to - i) as f64 / 40.0).min(1.0);
                let phase = std::f64::consts::TAU * tone * i as f64 / 8000.0;
                *x += (0.2 * edge * phase.sin()) as f32;
            }
        }
    }
    out
}

/// The spots a live session makes from `audio` in blocks of the page.
fn live(config: &str, audio: &[f32]) -> Vec<serde_json::Value> {
    let mut s = Session::new(&parse_config(config).unwrap(), &Assets::default()).unwrap();
    s.set_spots(r#"{"node":"SP0XXX","start_unix":0}"#).unwrap();
    s.set_spots_radio(RADIO).unwrap();
    let mut out = Vec::new();
    for b in audio.chunks(1024) {
        s.push_audio(b);
        if let Some(j) = s.take_spots() {
            let v: Vec<serde_json::Value> = serde_json::from_str(&j).unwrap();
            out.extend(v);
        }
    }
    out
}

const CQ: &str = "CQ CQ DE SP9ABC SP9ABC K";
const CQ2: &str = "CQ CQ DE DL1XYZ DL1XYZ K";

/// T67.42: a live session has no status events of its own; without them a spot had neither the speed nor the strength.
#[test]
fn a_live_spot_has_the_speed_and_strength_of_its_own_station() {
    let audio = sound(
        &[
            (CQ, 30.0, 700.0, 1.0),
            (CQ, 30.0, 700.0, 21.0),
            (CQ2, 22.0, 1100.0, 41.0),
            (CQ2, 22.0, 1100.0, 71.0),
        ],
        110.0,
    );
    let spots = live(
        r#"{"sample_rate":8000,"mode":"multi","decoder":"classic"}"#,
        &audio,
    );
    for (call, wpm) in [("SP9ABC", 30.0), ("DL1XYZ", 22.0)] {
        let v = spots
            .iter()
            .find(|v| v["call"] == call)
            .unwrap_or_else(|| panic!("no spot of {call}: {spots:?}"));
        let said = v["wpm"].as_f64().unwrap_or_else(|| panic!("no speed: {v}"));
        assert!((said / wpm - 1.0).abs() < 0.1, "{v}");
        assert!(v["snr_db"].as_f64().is_some_and(|x| x > 5.0), "{v}");
    }
}

/// A channel at a fixed tone has no track of the detector, so no strength is known: the spot leaves it out and never says zero.
#[test]
fn a_live_spot_leaves_out_what_is_not_known() {
    let audio = sound(&[(CQ, 25.0, 700.0, 1.0), (CQ, 25.0, 700.0, 21.0)], 40.0);
    let spots = live(
        r#"{"sample_rate":8000,"mode":"fixed","freq_hz":700,"decoder":"classic"}"#,
        &audio,
    );
    assert!(!spots.is_empty());
    for v in &spots {
        assert!(v.get("snr_db").is_none() && v["wpm"].is_number(), "{v}");
    }
}
