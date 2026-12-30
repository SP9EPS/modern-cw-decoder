#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! FUNC3.3: the callers of a DX station read next to it. The events of the DX station's engine are the same with and without them, and
//! the whole way (worker, DX card, tracker) finds where the station listens. The cost: `cargo run --release -p cw-engine --example
//! pileup_cost`.

use cw_engine::pileup::PILEUP_CHANNELS;
use cw_engine::{
    Command, DecoderKind, Engine, EngineConfig, EngineEvent, FileSource, Mode, PileupReader, Worker,
};
use cw_lang::dxlisten::{DxListenTracker, DxListenView};
use cw_lang::dxwatch::DxWatch;
use cw_sim::dxpile::{dxpile_render, dxpile_scene, DxPileScene};

fn cfg(mode: Mode) -> EngineConfig {
    EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode,
        decoder: DecoderKind::Neural {
            model_dir: concat!(env!("CARGO_MANIFEST_DIR"), "/../../models/cw-v1-s-v7").into(),
        },
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    }
}

/// The events of the worker over `audio`, the DX station at `dx_hz`.
fn work(audio: &[f32], dx_hz: f64, callers: bool) -> Vec<EngineEvent> {
    let source = FileSource::new(audio.to_vec(), 8000, false);
    let (w, rx) = Worker::spawn(cfg(Mode::Fixed { freq_hz: dx_hz }), Box::new(source)).unwrap();
    w.send(Command::SetPileup(callers));
    let ev = rx.iter().collect();
    w.stop();
    ev
}

/// What the program makes of the events (`cw-app`'s state).
fn follow(ev: &[EngineEvent], dx_call: &str) -> DxListenView {
    let mut watch = DxWatch::new(Some(dx_call.into()));
    let mut listen = DxListenTracker::new();
    let mut now = 0.0;
    for e in ev {
        match e {
            EngineEvent::Char { channel, ch } => watch.push(*channel, ch),
            EngineEvent::PileupWord(w) => listen.heard(&w.word, w.offset_hz),
            EngineEvent::Status {
                stream_time_s,
                channels,
                ..
            } => {
                now = *stream_time_s;
                for c in channels {
                    watch.set_key_silence(c.channel, c.key_silence_s);
                }
                watch.tick(now);
                listen.follow(&watch.view(now), now);
            }
            _ => {}
        }
    }
    listen.view(now)
}

/// Links with an offset, and how many of them are within 100 Hz of a caller of that callsign.
fn score(s: &DxPileScene, v: &DxListenView) -> (usize, usize) {
    let given: Vec<_> = v
        .links
        .iter()
        .filter_map(|l| Some((&l.call, l.offset_hz?)))
        .collect();
    let right = |call: &str, off: f64| {
        s.callers
            .iter()
            .any(|c| c.call == call && (c.freq_hz - s.dx.freq_hz - off).abs() <= 100.0)
    };
    let good = given.iter().filter(|(c, off)| right(c, *off)).count();
    (given.len(), good)
}

#[test]
fn the_callers_change_nothing_of_the_dx_station_and_show_where_it_listens() {
    let scene = dxpile_scene(10, 1003);
    let audio = dxpile_render(&scene);
    let (with, without) = std::thread::scope(|t| {
        let a = t.spawn(|| work(&audio, scene.dx.freq_hz, true));
        let b = t.spawn(|| work(&audio, scene.dx.freq_hz, false));
        (a.join().unwrap(), b.join().unwrap())
    });
    let dx_only = |ev: &[EngineEvent]| -> Vec<String> {
        ev.iter()
            .filter(|e| !matches!(e, EngineEvent::PileupWord(_)))
            .map(|e| format!("{e:?}"))
            .collect()
    };
    assert!(dx_only(&with) == dx_only(&without));
    assert_eq!(dx_only(&without).len(), without.len());
    let (given, good) = score(&scene, &follow(&with, &scene.dx.call));
    assert!(good >= 6 && good == given, "{good} of {given}");
    assert_eq!(score(&scene, &follow(&without, &scene.dx.call)), (0, 0));
}

#[test]
fn there_is_a_reader_only_next_to_one_cw_station_with_the_neural_decoder() {
    let made = |c: EngineConfig, on: bool| {
        let e = Engine::new(c).unwrap();
        let mut slot = None;
        PileupReader::sync(&mut slot, on, &e, 0.0).unwrap();
        slot.is_some()
    };
    let single = Mode::Single {
        target_hz: 600.0,
        capture_hz: 100.0,
    };
    let fixed = Mode::Fixed { freq_hz: 600.0 };
    assert!(made(cfg(single), true) && made(cfg(fixed.clone()), true));
    assert!(!made(cfg(fixed.clone()), false));
    assert!(!made(cfg(Mode::Multi { max_channels: 8 }), true));
    let classic = EngineConfig {
        decoder: DecoderKind::Classic,
        ..cfg(fixed.clone())
    };
    assert!(!made(classic, true));
    let rtty = EngineConfig {
        rtty: Some(cw_rtty::RttyConfig::default()),
        ..cfg(fixed)
    };
    assert!(!made(rtty, true));
}

#[test]
fn offsets_follow_the_dx_station_after_tuning_and_a_shift_and_times_go_on() {
    // one caller of 1500 Hz, read next to an engine without any signal at 600 Hz
    let mut scene = dxpile_scene(5, 1000);
    let caller = scene.callers.remove(0);
    scene.callers = vec![caller];
    let audio = dxpile_render(&scene);
    let f = scene.callers[0].freq_hz;
    let read = |act: &dyn Fn(&mut Engine, &mut PileupReader)| {
        let mut e = Engine::new(cfg(Mode::Fixed { freq_hz: 300.0 })).unwrap();
        let mut slot = None;
        PileupReader::sync(&mut slot, true, &e, 1000.0).unwrap();
        let mut r = slot.unwrap();
        act(&mut e, &mut r);
        let mut out = Vec::new();
        for b in audio.chunks(4000) {
            e.push_audio(b, &mut Vec::new());
            r.push_audio(b, &e, &mut out);
        }
        assert!(r.open_channels() <= PILEUP_CHANNELS);
        out.into_iter()
            .filter(|w| w.word.text == scene.callers[0].call)
            .collect::<Vec<_>>()
    };
    // (the DX station sends the same callsign on its own tone, so only one of the places is the caller's)
    let at = |words: &[cw_engine::PileupWord], offset: f64| {
        words.iter().any(|w| (w.offset_hz - offset).abs() < 100.0)
    };
    let plain = read(&|_, _| {});
    assert!(at(&plain, f - 300.0) && !at(&plain, f - 500.0), "{plain:?}");
    assert!(plain.iter().all(|w| w.word.t_start > 1000.0));
    let tuned = read(&|e, r| {
        e.set_mode(Mode::Fixed { freq_hz: 500.0 }, &mut Vec::new());
        r.retuned();
    });
    assert!(at(&tuned, f - 500.0) && !at(&tuned, f - 300.0), "{tuned:?}");
    let shifted = read(&|e, r| {
        e.shift_tracks(200.0);
        r.shift_tracks(200.0);
    });
    assert!(at(&shifted, f - 500.0) && !at(&shifted, f - 300.0));
}

#[test]
fn a_tracking_engine_gives_the_frequency_of_the_station_not_of_the_tone_that_was_set() {
    let scene = dxpile_scene(5, 1000);
    let audio = dxpile_render(&scene);
    let audio = &audio[..audio.len() / 2];
    let words = |target_hz: f64| {
        let mode = Mode::Single {
            target_hz,
            capture_hz: 100.0,
        };
        let mut e = Engine::new(cfg(mode)).unwrap();
        let mut slot = None;
        PileupReader::sync(&mut slot, true, &e, 0.0).unwrap();
        let mut out = Vec::new();
        for b in audio.chunks(4000) {
            e.push_audio(b, &mut Vec::new());
            slot.as_mut().unwrap().push_audio(b, &e, &mut out);
        }
        out
    };
    // 60 Hz beside the station: every offset is still counted from the station
    let got = words(scene.dx.freq_hz - 60.0);
    let mut seen = 0;
    for w in &got {
        for c in scene.callers.iter().filter(|c| c.call == w.word.text) {
            let own = w.offset_hz.abs() < 35.0; // the DX station sends the callsign too
            let off = w.offset_hz - (c.freq_hz - scene.dx.freq_hz);
            assert!(own || off.abs() < 35.0, "{w:?} {off}");
            seen += u32::from(!own);
        }
    }
    assert!(seen >= 3, "{got:?}");
    // a tone with no station near: nothing is known, so nothing is said
    assert!(words(3300.0).is_empty());
}

#[test]
fn another_tone_makes_the_worker_say_that_the_old_offsets_are_gone() {
    let source = FileSource::new(vec![0.0; 16_000], 8000, false);
    let (w, rx) = Worker::spawn(cfg(Mode::Fixed { freq_hz: 600.0 }), Box::new(source)).unwrap();
    drop(w);
    let quiet: Vec<EngineEvent> = rx.iter().collect();
    assert!(!quiet.iter().any(|e| matches!(e, EngineEvent::PileupReset)));
    // a live source that never ends: the commands are taken in their order
    struct Silence;
    impl cw_engine::AudioSource for Silence {
        fn read(&mut self, _: &mut [f32]) -> usize {
            0
        }
        fn is_finished(&self) -> bool {
            false
        }

        fn take_discontinuity(&mut self) -> bool {
            false
        }

        fn take_hole(&mut self) -> Option<f64> {
            None
        }
    }
    let (w, rx) = Worker::spawn(cfg(Mode::Fixed { freq_hz: 600.0 }), Box::new(Silence)).unwrap();
    w.send(Command::SetPileup(true));
    w.send(Command::SetMode(Mode::Fixed { freq_hz: 800.0 }));
    // the band moved under the tone (T39.36), then the radio went somewhere else
    w.send(Command::TurnDial(-40.0));
    w.send(Command::LeaveBand(Mode::Fixed { freq_hz: 800.0 }));
    w.stop();
    let resets = rx
        .iter()
        .filter(|e| matches!(e, EngineEvent::PileupReset))
        .count();
    assert_eq!(resets, 2);
}
