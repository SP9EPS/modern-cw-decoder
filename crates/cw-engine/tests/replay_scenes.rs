#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The film of a contact (FUNC5.1, `cw_lang::replay`) on sound from the simulator, read by the default model: the seven scenes of
//! the task. The thresholds were written down before the code (`docs/QUESTIONS.md`, "2026-12-23 — FUNC5.1").
//!
//! `cargo test -p cw-engine --test replay_scenes -- --nocapture` prints the numbers.

#[path = "common/scene.rs"]
mod scene;

use cw_core::token::token_str;
use cw_lang::replay::{SceneKind, Script, Voice, LEAD_S, MAX_FILM_S, MIN_FILM_S};
use cw_sim::keying::Mark;
use scene::{dx, films, keyed, scene, Scene, Sent, DX_HZ, ME, WPM};

/// Threshold 4: the scene of the callsign against its keying, seconds.
const SCENE_TOL_S: f64 = 0.3;
/// Threshold 5: letters of the DX over their own keying.
const PLACED_MIN: f64 = 0.9;

fn slots(f: &Script) -> String {
    f.slots
        .iter()
        .map(|s| s.letter.map_or("_", |_| token_str(s.token).unwrap()))
        .collect()
}

/// Thresholds 2, 4 and 6 for one film; `call` is the over in which the DX sends the whole callsign. Returns the letters of the DX
/// and how many of them stand over their own keying (threshold 5, counted over all scenes).
fn check(scene: &Scene, f: &Script, call: &Sent) -> (usize, usize) {
    let name = scene.name;
    assert!((MIN_FILM_S..=MAX_FILM_S).contains(&f.film_s), "{name}");
    let of_dx: Vec<&Sent> = scene.sent.iter().filter(|s| s.hz == DX_HZ).collect();
    let (_, chars) = keyed(call);
    let own = f
        .scenes
        .iter()
        .find(|s| s.kind == SceneKind::OwnCall)
        .unwrap();
    let want = (
        f.film_time(chars[0].1).unwrap(),
        f.film_time(chars[ME.len() - 1].2).unwrap(),
    );
    println!(
        "  film {:.1} s, pieces {:.1?}, slots {}, callers {:?}, scene off by {:+.2} / {:+.2} s",
        f.film_s,
        f.pieces,
        slots(f),
        f.callers,
        own.t0 - want.0,
        own.t1 - want.1
    );
    assert!((own.t0 - want.0).abs() <= SCENE_TOL_S, "{name}");
    assert!((own.t1 - want.1).abs() <= SCENE_TOL_S, "{name}");
    // the first answer by its keying: the first over of this film that begins with the callsign or a part of it
    let answer = of_dx
        .iter()
        .filter(|s| s.text.starts_with("SP9") && s.t0 >= f.pieces[0].0)
        .map(|s| s.t0)
        .fold(f64::INFINITY, f64::min);
    assert!(
        answer - f.pieces[0].0 <= LEAD_S + SCENE_TOL_S,
        "{name}: begins {:.2} s before the answer",
        answer - f.pieces[0].0
    );
    let marks: Vec<Mark> = of_dx.iter().flat_map(|s| keyed(s).0).collect();
    for w in f.pieces.windows(2) {
        let (a, b) = (w[0].1, w[1].0);
        assert!(
            marks.iter().all(|m| m.t_off <= a || m.t_on >= b),
            "{name}: the cut {a:.2}..{b:.2} takes keying of the DX"
        );
    }
    let sent: Vec<(u8, f64, f64)> = of_dx.iter().flat_map(|s| keyed(s).1).collect();
    let mut n = (0, 0);
    let near = 1.5 * 1.2 / WPM;
    for l in f.letters.iter().filter(|l| l.voice == Voice::Dx) {
        let mid = 0.5 * (l.t0 + l.t1);
        n.0 += 1;
        n.1 += usize::from(sent.iter().any(|&(token, a, b)| {
            token == l.token
                && f.film_time(a).is_some_and(|t| t - near <= mid)
                && f.film_time(b).is_some_and(|t| mid <= t + near)
        }));
    }
    n
}

#[test]
fn the_scenes_of_the_task_become_the_right_films() {
    let caller = |text, hz, wpm, t0| Sent {
        text,
        hz,
        db: -3.0,
        wpm,
        t0,
    };
    let solo = scene(
        "the DX alone",
        vec![dx("TU UP", 4.0), dx("SP9QSO 5NN", 14.0), dx("TU UP", 22.0)],
        vec![(9.0, 11.5), (19.2, 21.2)],
        32.0,
    );
    let pile = Scene {
        multi: true,
        ..scene(
            "the DX and a pile-up",
            vec![
                dx("TU UP", 4.0),
                dx("SP9QSO 5NN", 16.0),
                dx("TU UP", 24.0),
                caller("K1QRZ K1QRZ", 1000.0, 28.0, 8.0),
                caller("DL5QSL DL5QSL", 1300.0, 25.0, 8.5),
                caller("F6QTH F6QTH", 1600.0, 30.0, 9.0),
                caller("G4QRN G4QRN", 1900.0, 27.0, 8.2),
            ],
            vec![(21.2, 23.2)],
            34.0,
        )
    };
    let twice = scene(
        "the callsign given twice",
        vec![dx("SP9QSO SP9QSO 5NN", 14.0), dx("TU", 26.0)],
        vec![(22.6, 24.6)],
        36.0,
    );
    let partial = scene(
        "a part of the callsign, then the whole",
        vec![dx("SP9?", 12.0), dx("SP9QSO 5NN", 20.0), dx("TU", 28.0)],
        vec![(15.5, 18.8), (25.2, 27.0)],
        38.0,
    );
    // the last dash of the last letter is lost: O is read as M
    let call = dx("SP9QSO 5NN", 14.0);
    let o = keyed(&call).1[5];
    let dot = 1.2 / WPM;
    let unread = Scene {
        lost: vec![(o.2 - 3.5 * dot, o.2 + 0.5 * dot)],
        ..scene(
            "a letter not read",
            vec![call, dx("TU", 28.0)],
            vec![(19.2, 21.0)],
            38.0,
        )
    };
    let two = scene(
        "two contacts one after another",
        vec![
            dx("SP9QSO 5NN", 10.0),
            dx("TU", 18.0),
            dx("SP9QSO 599", 26.0),
            dx("TU", 34.0),
        ],
        vec![(15.2, 17.0), (31.4, 33.2)],
        44.0,
    );
    let none = scene(
        "no answer",
        vec![dx("TU UP", 4.0), dx("K1QRZ 5NN", 14.0), dx("TU UP", 21.0)],
        vec![(9.0, 11.5)],
        58.0,
    );

    let all = [&solo, &pile, &twice, &partial, &unread, &two, &none];
    // independent engines: one thread for each scene
    let made: Vec<Vec<Script>> = std::thread::scope(|s| {
        let running: Vec<_> = all.iter().map(|x| s.spawn(move || films(x))).collect();
        running.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let want = [
        (vec![1], ME),
        (vec![1], ME),
        (vec![0], ME),
        (vec![1], ME),
        (vec![0], "SP9QS_"),
        (vec![0, 2], ME),
        (vec![], ME),
    ];
    let mut placed = (0, 0);
    for ((scene, films), (calls, read)) in all.iter().zip(&made).zip(want) {
        assert_eq!(films.len(), calls.len(), "{}", scene.name);
        for (f, i) in films.iter().zip(calls) {
            let (n, over) = check(scene, f, &scene.sent[i]);
            placed = (placed.0 + n, placed.1 + over);
            assert_eq!(slots(f), read, "{}", scene.name);
            for s in &f.slots {
                if let Some(l) = s.letter {
                    assert_eq!(f.letters[l].token, s.token);
                }
            }
        }
    }
    println!("letters of the DX over their own keying: {placed:?}");
    assert!(placed.1 as f64 >= PLACED_MIN * placed.0 as f64);
    assert_eq!(made[1][0].callers, Some(4));
    assert!(made[0][0].callers.is_none());
    // the long silence before the last `TU` of that scene was cut (threshold 6 has something to look at)
    assert_eq!(made[4][0].cuts().len(), 1);
}

/// Not a scene and without a threshold: how many films come out when the DX answers `gap` seconds after the end of a mute of 2.5 s
/// (`docs/results/func5-scenariusz.md`).
#[test]
#[ignore = "a measurement, about 20 s"]
fn digital_silence_probe() {
    for mute_db in [f64::NEG_INFINITY, -40.0, -20.0] {
        for gap in [0.2, 0.5, 1.0, 2.5, 4.0] {
            let runs: Vec<Scene> = [20.0, 26.0, 32.0]
                .iter()
                .flat_map(|&wpm| (0..4).map(move |i| (wpm, 14.0 + 0.037 * f64::from(i))))
                .map(|(wpm, t0)| {
                    let call = Sent {
                        wpm,
                        ..dx("SP9QSO 5NN", t0)
                    };
                    Scene {
                        mute_db,
                        ..scene(
                            "probe",
                            vec![dx("TU UP", 4.0), call, dx("TU UP", 24.0)],
                            vec![(t0 - gap - 2.5, t0 - gap)],
                            32.0,
                        )
                    }
                })
                .collect();
            let n: usize = runs
                .chunks(4)
                .map(|c| {
                    std::thread::scope(|s| {
                        let h: Vec<_> = c.iter().map(|x| s.spawn(move || films(x).len())).collect();
                        h.into_iter().map(|h| h.join().unwrap()).sum::<usize>()
                    })
                })
                .sum();
            println!("mute {mute_db} dB, gap {gap} s: {n} of {}", runs.len());
        }
    }
}
