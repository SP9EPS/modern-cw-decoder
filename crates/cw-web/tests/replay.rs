//! "Replay of the DX" in a session (FUNC5.4): the sound of the scenes of `cw_lang::replay` goes the way of the page.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code)]
#[path = "../../cw-engine/tests/common/scene.rs"]
mod scene;

use cw_web::replay::Film;
use cw_web::{parse_config, Assets, Session};
use scene::{dx, films, scene, sound, Scene, ME};
use std::path::Path;

fn session(my_call: &str, decoder: &str) -> Session {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |f: &str| std::fs::read(root.join("models/cw-v1-s-v7").join(f)).unwrap();
    let assets = Assets {
        model_meta: String::from_utf8(read("model.json")).unwrap(),
        model_stream: read("model-stream.onnx"),
        ..Assets::default()
    };
    let config = serde_json::json!({"sample_rate": 8000, "mode": "fixed", "freq_hz": 600.0, "decoder": decoder, "my_call": my_call});
    Session::new(&parse_config(&config.to_string()).unwrap(), &assets).unwrap()
}

/// Feeds a scene in blocks of 0.1 s up to `until` seconds; the films given out on the way.
fn feed(s: &mut Session, scene: &Scene, until: f64) -> Vec<Film> {
    let mut out = Vec::new();
    for (i, block) in sound(scene).chunks(800).enumerate() {
        let t = i as f64 * 0.1;
        if t >= until {
            break;
        }
        s.set_transmitting(scene.tx.iter().any(|&(a, b)| t >= a - 0.05 && t < b - 0.05));
        s.push_audio(block);
        out.extend(std::iter::from_fn(|| s.take_film()));
    }
    out
}

fn contact() -> Scene {
    scene(
        "a contact",
        vec![
            dx("TU VK0QRV UP", 4.0),
            dx("SP9QSO 5NN", 14.0),
            dx("TU VK0QRV UP", 22.0),
        ],
        vec![(10.0, 12.0), (19.4, 21.0)],
        34.0,
    )
}

#[test]
fn a_session_gives_the_film_of_the_scenario_with_its_sound_once() {
    let scene = contact();
    let want = &films(&scene)[0];
    let mut s = session(ME, "neural");
    let made = feed(&mut s, &scene, 34.0);
    assert_eq!(made.len(), 1);
    let v: serde_json::Value = serde_json::from_str(&made[0].json).unwrap();
    let texts = |v: &serde_json::Value| -> String {
        let l = v["letters"].as_array().unwrap().iter();
        l.map(|l| l["text"].as_str().unwrap()).collect()
    };
    let expected = serde_json::to_value(want).unwrap();
    assert_eq!(texts(&v["script"]), texts(&expected));
    assert_eq!(v["script"]["dx"], "VK0QRV");
    assert!((v["script"]["wpm"].as_f64().unwrap() - 26.0).abs() < 1.5);
    // the sound is that of the pieces, sample for sample
    let audio = sound(&scene);
    let mut k = 0;
    for p in v["script"]["pieces"].as_array().unwrap() {
        let at = |i: usize| (p[i].as_f64().unwrap() * 8000.0).round() as usize;
        for x in &audio[at(0)..at(1)] {
            assert!((f32::from(made[0].sound[k]) / 32767.0 - x).abs() < 1e-4);
            k += 1;
        }
    }
    assert_eq!(k, made[0].sound.len());
    s.finish();
    assert!(s.take_film().is_none());
}

#[test]
fn a_contact_going_on_has_a_film_so_far_and_the_end_of_the_session_keeps_it() {
    let scene = contact();
    let mut s = session(ME, "neural");
    assert!(feed(&mut s, &scene, 19.0).is_empty());
    let now = s.film_now().unwrap();
    assert!(now.json.contains("own_call") && !now.sound.is_empty());
    s.finish();
    assert!(s.take_film().is_some() && s.take_film().is_none());
}

#[test]
fn without_a_callsign_or_with_rtty_there_is_no_film() {
    for mut s in [session("", "neural"), session(ME, "rtty")] {
        assert!(feed(&mut s, &contact(), 34.0).is_empty());
        s.finish();
        assert!(s.take_film().is_none() && s.film_now().is_none());
    }
}

#[test]
fn a_callsign_set_on_the_way_counts_from_then_on() {
    let scene = contact();
    let mut s = session("", "neural");
    let audio = sound(&scene);
    s.push_audio(&audio[..10 * 8000]);
    s.set_alert(ME, true, true).unwrap();
    s.push_audio(&audio[10 * 8000..]);
    s.finish();
    let film = s.take_film().unwrap();
    let v: serde_json::Value = serde_json::from_str(&film.json).unwrap();
    let from = v["script"]["pieces"][0][0].as_f64().unwrap();
    assert!(from >= 10.0, "{from}");
}

#[test]
fn a_new_callsign_keeps_the_film_of_the_contact_that_has_just_ended() {
    let mut s = session(ME, "neural");
    assert!(feed(&mut s, &contact(), 25.8).is_empty());
    s.set_alert("SP9QS", true, true).unwrap();
    let film = s.take_film().unwrap();
    let v: serde_json::Value = serde_json::from_str(&film.json).unwrap();
    assert_eq!(v["me"], ME);
    assert!(s.take_film().is_none());
}
