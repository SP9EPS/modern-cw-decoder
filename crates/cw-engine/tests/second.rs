#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The second opinion in the engine (T67.7, SPEC §35): signals from cw_sim::render, the network is either the default one in heavy
//! noise or a tiny one that reads everything badly.

use cw_core::decoder::DecodedChar;
use cw_core::rng::Rng;
use cw_core::token::SPACE;
use cw_engine::{
    ContextConfig, DecoderKind, Engine, EngineConfig, EngineError, EngineEvent, Mode, SecondOpinion,
};
use cw_sim::dist::sample_fist;
use cw_sim::fading::Fading;
use cw_sim::keying::{Fist, FistKind, Mark};
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use cw_testkit::blocks;
use std::path::{Path, PathBuf};

const TEXT: &str = "CQ TEST DE SP9ABC SP9ABC TEST";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A callsign book with the station of [`TEXT`] in it, in the folder of the test.
fn book() -> PathBuf {
    let path = cw_testkit::temp_dir().join("cw-second-scp.txt");
    std::fs::write(&path, "# test\nSP9ABC\nDL1XYZ\n").unwrap();
    path
}

fn sound(text: &str, wpm: f64, snr_db: f64, seed: u64) -> Vec<f32> {
    keyed_by(Fist::machine(wpm), text, snr_db, seed)
}

fn keyed_by(fist: Fist, text: &str, snr_db: f64, seed: u64) -> Vec<f32> {
    clip(fist, text, snr_db, seed).0
}

/// The sound of `text` by a machine at the tone `hz`.
fn tone(text: &str, wpm: f64, snr_db: f64, seed: u64, hz: f64) -> Vec<f32> {
    clip_at(Fist::machine(wpm), text, snr_db, seed, hz).0
}

/// The sound of `text`, 2 s of noise before it and 3 s after it, and when the key was down.
fn clip(fist: Fist, text: &str, snr_db: f64, seed: u64) -> (Vec<f32>, Vec<Mark>) {
    clip_at(fist, text, snr_db, seed, 600.0)
}

fn clip_at(fist: Fist, text: &str, snr_db: f64, seed: u64, hz: f64) -> (Vec<f32>, Vec<Mark>) {
    let sc = Scenario {
        seed,
        lead_in_s: 2.0,
        lead_out_s: 3.0,
        min_content_s: 0.0,
        primary: Station {
            text: text.into(),
            fist,
            tx: TxParams::clean(hz),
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
    };
    let (audio, labels) = render(&sc);
    (audio, labels.marks)
}

fn config(model: &str, second: Option<SecondOpinion>) -> EngineConfig {
    EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder: DecoderKind::Neural {
            model_dir: root().join(model),
        },
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: Some(ContextConfig {
            cty_path: None,
            lm_path: root().join("models/lm-v1.json"),
            scp_path: Some(book()),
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
            second,
        }),
    }
}

fn opinion(at_once: usize) -> Option<SecondOpinion> {
    Some(SecondOpinion {
        lm_path: root().join("models").join(cw_engine::SECOND_LM_FILE),
        at_once,
        talk: false,
        in_parts: false,
        later_sound: false,
        one_station: false,
        foreign: None,
    })
}

fn run(cfg: EngineConfig, split: &[&[f32]]) -> Vec<EngineEvent> {
    let mut e = Engine::new(cfg).unwrap();
    let mut ev = Vec::new();
    for b in split {
        e.push_audio(b, &mut ev);
    }
    e.finish(&mut ev);
    ev
}

fn chars(ev: &[EngineEvent]) -> Vec<DecodedChar> {
    ev.iter()
        .filter_map(|e| match e {
            EngineEvent::Char { ch, .. } => Some(ch.clone()),
            _ => None,
        })
        .collect()
}

/// (`raw`, `ctx`, `second`) of the revisions.
fn revisions(ev: &[EngineEvent]) -> Vec<(String, String, bool)> {
    ev.iter()
        .filter_map(|e| match e {
            EngineEvent::Revision {
                raw, ctx, second, ..
            } => Some((raw.clone(), ctx.clone(), *second)),
            _ => None,
        })
        .collect()
}

/// The text that is shown in the end: a revision takes the place of the characters between its two times.
fn shown(ev: &[EngineEvent]) -> String {
    const EPS: f64 = 1e-6;
    let revised = |e: &EngineEvent| match e {
        EngineEvent::Revision {
            t_start,
            t_end,
            ctx_tokens,
            ..
        } => Some((*t_start, *t_end, ctx_tokens.clone())),
        _ => None,
    };
    let mut parts: Vec<(f64, f64, Vec<u8>)> = ev.iter().filter_map(revised).collect();
    let mut own = chars(ev);
    own.retain(|c| {
        let is_in = |p: &(f64, f64, _)| c.time_s >= p.0 - EPS && c.time_s <= p.1 + EPS;
        !parts.iter().any(is_in)
    });
    parts.extend(own.iter().map(|c| (c.time_s, c.time_s, vec![c.token])));
    parts.sort_by(|a, b| a.0.total_cmp(&b.0));
    cw_core::token::decode(&parts.into_iter().flat_map(|p| p.2).collect::<Vec<_>>())
}

/// The final text of the one channel, and its callsigns with how often each was heard. The events have their places: the first one, empty, right after
/// the opening, the last one right before the closing, the times never go back, and no letter comes to a text that was out already.
fn final_text(ev: &[EngineEvent]) -> (Vec<DecodedChar>, Vec<(String, u32)>) {
    let is_final = |e: &EngineEvent| matches!(e, EngineEvent::FinalText { .. });
    let (mut out, mut calls, mut last) = (Vec::new(), Vec::new(), f64::NEG_INFINITY);
    let mut open = false;
    for (i, e) in ev.iter().enumerate() {
        match e {
            EngineEvent::ChannelOpened { .. } => {
                assert!(is_final(&ev[i + 1]), "the channel says that it has one");
            }
            EngineEvent::ChannelClosed { .. } => assert!(is_final(&ev[i - 1])),
            EngineEvent::FinalText {
                t, chars, calls: c, ..
            } => {
                assert!(open || (chars.is_empty() && c.is_empty()));
                open = true;
                assert!(*t >= last, "{t} after {last}");
                assert!(chars.iter().all(|c| c.time_s <= *t + 1e-9));
                let new = |c: &DecodedChar| c.token == SPACE || c.time_s > last;
                assert!(chars.iter().all(new), "{last}: {chars:?}");
                last = *t;
                out.extend(chars.iter().cloned());
                calls.extend(c.iter().map(|c| (c.text.clone(), c.seen)));
            }
            _ => {}
        }
    }
    assert!(out.is_sorted_by(|a, b| a.time_s <= b.time_s));
    (out, calls)
}

/// The clip read while it goes on, as on the air: a revision that comes after `ROLLING_HORIZON_S` is not shown any more, and no character waits
/// longer than that for its final text, if there is one.
fn run_in_parts(mut cfg: EngineConfig, audio: &[f32]) -> Vec<EngineEvent> {
    let mut judged = false;
    if let Some(c) = &mut cfg.context {
        c.rolling = true;
        judged = c.second.is_some();
    }
    let mut e = Engine::new(cfg).unwrap();
    let mut ev = Vec::new();
    // the times of the characters that have no final text yet
    let mut waiting: Vec<f64> = Vec::new();
    let mut now_s = 0.0;
    for b in audio.chunks(1024) {
        let from = ev.len();
        e.push_audio(b, &mut ev);
        e.settle_context(&mut ev);
        now_s += b.len() as f64 / 8000.0;
        for x in &ev[from..] {
            match x {
                EngineEvent::Char { ch, .. } if judged => waiting.push(ch.time_s),
                EngineEvent::FinalText { t, .. } => waiting.retain(|c| *c > *t + 1e-9),
                _ => {}
            }
        }
        if let Some(first) = waiting.first() {
            let waits_s = now_s - first;
            assert!(
                waits_s < cw_engine::ROLLING_HORIZON_S,
                "{waits_s} at {now_s}"
            );
        }
    }
    e.finish(&mut ev);
    ev
}

#[test]
fn a_transmission_the_network_hears_badly_is_read_again() {
    let audio = sound(TEXT, 22.0, -11.0, 1);
    let v7 = "models/cw-v1-s-v7";
    let plain = run(config(v7, None), &[&audio]);
    let with = run(config(v7, opinion(0)), &[&audio]);
    // the characters come as ever
    assert_eq!(chars(&plain), chars(&with));
    assert!(revisions(&plain).iter().all(|r| !r.2));
    let revs = revisions(&with);
    assert_eq!(revs.len(), 1, "{revs:?}");
    assert!(
        revs[0].2 && revs[0].0 != TEXT && revs[0].1 == TEXT,
        "{revs:?}"
    );
    // every character has its time, about where the network has written something of its own
    let heard: Vec<f64> = chars(&with).iter().map(|c| c.time_s).collect();
    for e in &with {
        if let EngineEvent::Revision {
            ctx_tokens,
            ctx_times,
            ..
        } = e
        {
            assert_eq!(ctx_times.len(), ctx_tokens.len());
            assert!(ctx_times.is_sorted());
            let (first, last) = (ctx_times[0], ctx_times[ctx_times.len() - 1]);
            assert!((first - heard[0]).abs() < 2.0, "{first} {}", heard[0]);
            assert!((last - heard[heard.len() - 1]).abs() < 2.0, "{last}");
        }
    }
    // the final text is what is shown in the end, every character of it certain, and so are its callsigns
    let no_final = |e: &EngineEvent| !matches!(e, EngineEvent::FinalText { .. });
    assert!(plain.iter().all(no_final));
    let (text, calls) = final_text(&with);
    assert_eq!(cw_core::decoder::chars_to_string(&text).trim(), TEXT);
    assert!(text.iter().all(|c| c.confidence > 0.999));
    let sp9 = |n: u32| ("SP9ABC".to_string(), n);
    assert_eq!(calls, [sp9(1), sp9(2)]);
    // neither the cut of the audio nor the turns change the text
    let split = run(config(v7, opinion(2)), &blocks(&audio));
    assert_eq!(revisions(&split), revs);
    assert_eq!(final_text(&split), (text, calls));
}

#[test]
fn a_strong_transmission_is_left_to_the_network() {
    let audio = sound(TEXT, 22.0, 15.0, 6);
    let v7 = "models/cw-v1-s-v7";
    let revs = |second| revisions(&run(config(v7, second), &[&audio]));
    let with = revs(opinion(0));
    assert!(with.iter().all(|r| !r.2), "{with:?}");
    assert_eq!(with, revs(None));
    // its final text is the one of the network
    let ev = run(config(v7, opinion(0)), &[&audio]);
    let (text, _) = final_text(&ev);
    assert_eq!(cw_core::decoder::chars_to_string(&text).trim(), TEXT);
    assert!(text.iter().any(|c| c.confidence < 0.999));
}

/// Two transmissions with a silence between them: the text of the first one is out long before the second one ends.
#[test]
fn the_final_text_comes_transmission_by_transmission() {
    let mut audio = sound("DE SP9ABC", 22.0, -10.0, 3);
    audio.extend(sound("DE DL1XYZ", 22.0, -10.0, 5));
    let mut e = Engine::new(config("models/cw-v1-s-v7", opinion(0))).unwrap();
    let mut ev = Vec::new();
    let mut when = Vec::new();
    for (i, b) in audio.chunks(800).enumerate() {
        let from = ev.len();
        e.push_audio(b, &mut ev);
        e.settle_context(&mut ev);
        for x in &ev[from..] {
            if let EngineEvent::FinalText { chars, calls, .. } = x {
                if !chars.is_empty() {
                    let text = cw_core::decoder::chars_to_string(chars);
                    let call: Vec<String> = calls.iter().map(|c| c.text.clone()).collect();
                    when.push((
                        (i + 1) as f64 * 0.1,
                        chars[chars.len() - 1].time_s,
                        text,
                        call,
                    ));
                }
            }
        }
    }
    e.finish(&mut ev);
    assert_eq!(when.len(), 2, "{when:?}");
    let want = [("DE SP9ABC ", "SP9ABC"), ("DE DL1XYZ ", "DL1XYZ")];
    for ((at, last, text, calls), (want, call)) in when.iter().zip(want) {
        assert_eq!(
            (text.as_str(), calls.as_slice()),
            (want, &[call.to_string()][..])
        );
        // the silence that ends it, and what the network looks ahead
        assert!((1.5..2.6).contains(&(at - last)), "{at} {last}");
    }
    assert_eq!(final_text(&ev).1.len(), 2);
}

/// A long sign of a slow station takes more than the 1.5 s that end a transmission; the word is not over with it.
#[test]
fn a_slow_station_sends_whole_words() {
    let v7 = "models/cw-v1-s-v7";
    for (text, call, wpm) in [
        ("CQ DE DL0ABC DL0ABC K", "DL0ABC", 14.0),
        ("CQ DE SP9ABC SP9ABC K", "SP9ABC", 12.0),
        ("DE 9A0A 9A0A K", "9A0A", 10.0),
    ] {
        let audio = sound(text, wpm, 12.0, 4);
        let whole = run(config(v7, opinion(0)), &[&audio]);
        let is_end = |e: &&EngineEvent| matches!(e, EngineEvent::FinalText { .. });
        let parts = whole.iter().filter(is_end).count();
        assert!(
            parts > 3,
            "{text}: the silence of a sign ended no transmission"
        );
        let (last, calls) = final_text(&whole);
        assert_eq!(cw_core::decoder::chars_to_string(&last).trim(), text);
        let twice = [1, 2].map(|n| (call.to_string(), n));
        assert_eq!(calls, twice, "{text} at {wpm} WPM");
        // the same when it comes little by little
        for at_once in [0, 2] {
            let split = run(config(v7, opinion(at_once)), &blocks(&audio));
            assert_eq!(final_text(&split), (last.clone(), calls.clone()), "{text}");
        }
        // and when it is read in parts
        let (last, calls) = final_text(&run(config(v7, in_parts()), &[&audio]));
        assert_eq!(cw_core::decoder::chars_to_string(&last).trim(), text);
        assert_eq!(calls, twice, "{text} in parts");
    }
}

/// The configuration with a list of ordinary traffic that knows the station of `text`, which is not in [`book`].
fn with_list(cfg: &EngineConfig, name: &str, content: &[u8]) -> EngineConfig {
    let path = cw_testkit::temp_dir().join(format!("cw-second-active-{name}.txt"));
    std::fs::write(&path, content).unwrap();
    let mut cfg = cfg.clone();
    cfg.context.as_mut().unwrap().active_path = Some(path);
    cfg
}

const LIST: &[u8] = b"# Test, 1 May to 2 June 2026.\n* 1\nK9XYZ 40\nSP9ABC 5\n";

#[test]
fn the_list_of_ordinary_traffic_works_in_ordinary_traffic_only() {
    let audio = sound("CQ CQ DE K9XYZ K9XYZ K", 24.0, -6.0, 5);
    let mut cfg = config("testdata/model-tiny", opinion(0));
    let known = |ev: &[EngineEvent]| {
        let exact = |c: &cw_lang::CallCandidate| {
            c.text == "K9XYZ" && c.status == cw_lang::calltracker::CallStatus::Exact
        };
        let of = |e: &EngineEvent| match e {
            EngineEvent::CallCandidate(c) => exact(c),
            EngineEvent::FinalText { calls, .. } => calls.iter().any(exact),
            _ => false,
        };
        ev.iter().any(of)
    };
    let all = |cfg: &EngineConfig| run(cfg.clone(), &[&audio]);
    // the shortest form of a number that reads back as the same one, so the same text is the same events to the bit
    let bits = |cfg: &EngineConfig| format!("{:?}", all(cfg));
    let without = all(&cfg);
    let with = all(&with_list(&cfg, "good", LIST));
    assert!(known(&with) && !known(&without), "{with:?}");
    assert!(final_text(&with).1.iter().any(|c| c.0 == "K9XYZ"));
    // in a contest and with a DX station nothing changes, and neither does it with a file that is no such list
    let contest = cw_engine::ContextProfile::Contest {
        exchange: cw_lang::ExchangeFormat::RstZone,
    };
    for profile in [contest, cw_engine::ContextProfile::Dx { dx_call: None }] {
        cfg.context.as_mut().unwrap().profile = profile;
        assert_eq!(bits(&cfg), bits(&with_list(&cfg, "other", LIST)));
    }
    cfg.context.as_mut().unwrap().profile = cw_engine::ContextProfile::General;
    let without = bits(&cfg);
    let bad: [&[u8]; 3] = [b"", b"* 1\nK9XYZ\n", b"K9XYZ\nSP9ABC\n"];
    for (i, b) in bad.into_iter().enumerate() {
        assert_eq!(without, bits(&with_list(&cfg, &format!("bad{i}"), b)));
    }
    let mut missing = with_list(&cfg, "gone", b"");
    missing.context.as_mut().unwrap().active_path = Some("no/such/list.txt".into());
    assert_eq!(without, bits(&missing));
}

#[test]
fn the_list_is_for_many_stations_as_long_as_one_place_says_so() {
    use cw_engine::{active_calls_wanted, ACTIVE_CALLS_FOR_MANY};
    let general = cw_engine::ContextProfile::General;
    assert!(active_calls_wanted(&general, false));
    assert_eq!(active_calls_wanted(&general, true), ACTIVE_CALLS_FOR_MANY);
    let dx = cw_engine::ContextProfile::Dx { dx_call: None };
    assert!(!active_calls_wanted(&dx, false) && !active_calls_wanted(&dx, true));
}

fn in_parts() -> Option<SecondOpinion> {
    opinion(0).map(|s| SecondOpinion {
        in_parts: true,
        later_sound: true,
        ..s
    })
}

/// How long a callsign waits for its final text (s, from the time of its last character), pushed in as on the air; and the events.
fn waits(cfg: EngineConfig, audio: &[f32]) -> (Vec<f64>, Vec<EngineEvent>) {
    let mut e = Engine::new(cfg).unwrap();
    let (mut ev, mut waits) = (Vec::new(), Vec::new());
    for (i, b) in audio.chunks(800).enumerate() {
        let from = ev.len();
        e.push_audio(b, &mut ev);
        e.settle_context(&mut ev);
        for x in &ev[from..] {
            if let EngineEvent::FinalText { chars, .. } = x {
                let now_s = (i + 1) as f64 * 0.1;
                waits.extend(chars.iter().map(|c| now_s - c.time_s));
            }
        }
    }
    e.finish(&mut ev);
    (waits, ev)
}

#[test]
fn a_transmission_in_parts_is_corrected_while_it_goes_on() {
    let v7 = "models/cw-v1-s-v7";
    let reference = [TEXT; 3].join(" = ");
    let audio = sound(&reference, 22.0, -9.0, 7);
    let longest = |w: &[f64]| w.iter().copied().fold(0.0, f64::max);
    let (whole, ev) = waits(config(v7, opinion(0)), &audio);
    assert!(longest(&whole) > 20.0);
    let raw = chars(&ev);
    let (parts, ev) = waits(config(v7, in_parts()), &audio);
    assert!(longest(&parts) < 7.0, "{}", longest(&parts));
    assert_eq!(chars(&ev), raw);
    // the text is whole, on the screen and in the final text
    assert_eq!(shown(&ev), reference);
    let (text, calls) = final_text(&ev);
    let text = cw_core::decoder::chars_to_string(&text);
    assert_eq!(text.trim(), reference);
    assert_eq!(calls.last(), Some(&("SP9ABC".to_string(), 6)));
    // outside of a conversation nothing is settled and nothing comes too late
    let settled = |e: &EngineEvent| matches!(e, EngineEvent::Settled { .. });
    assert!(!ev.iter().any(settled));
}

/// T74.1b: a conversation hears two seconds more after a segment; the text is whole, nothing comes too late, and the switch turns it off.
#[test]
fn a_conversation_hears_more_of_the_sound_after_a_segment() {
    let reference = [TEXT; 4].join(" = ");
    let audio = sound(&reference, 22.0, 0.0, 7);
    let run = |later_sound| {
        let second = in_parts().map(|s| SecondOpinion { later_sound, ..s });
        let mut cfg = many(second, true);
        cfg.mode = config("models/cw-v1-s-v7", None).mode;
        waits(cfg, &audio).1
    };
    let (rule, today) = (run(true), run(false));
    assert_eq!(chars(&rule), chars(&today));
    for ev in [&rule, &today] {
        assert_eq!(shown(ev).trim(), reference);
        let (text, _) = final_text(ev);
        assert_eq!(cw_core::decoder::chars_to_string(&text).trim(), reference);
        let late = |e: &EngineEvent| matches!(e, EngineEvent::Settled { late, .. } if *late > 0);
        assert!(!ev.iter().any(late));
    }
    // other borders
    let ends = |ev: &[EngineEvent]| -> Vec<f64> {
        let end = |e: &EngineEvent| match e {
            EngineEvent::Settled { t, .. } => Some(*t),
            _ => None,
        };
        ev.iter().filter_map(end).collect()
    };
    assert!(ends(&rule).len() >= 3 && ends(&rule) != ends(&today));
}

/// The events of one channel.
fn of_channel(ev: &[EngineEvent], id: u32) -> Vec<EngineEvent> {
    let own = |e: &&EngineEvent| match e {
        EngineEvent::ChannelOpened { channel, .. }
        | EngineEvent::ChannelClosed { channel, .. }
        | EngineEvent::Char { channel, .. }
        | EngineEvent::Revision { channel, .. }
        | EngineEvent::FinalText { channel, .. } => *channel == id,
        _ => false,
    };
    ev.iter().filter(own).cloned().collect()
}

/// T67.32: three stations at once, each with a channel of its own.
#[test]
fn several_channels_are_corrected_while_their_stations_send() {
    let reference = [TEXT; 2].join(" = ");
    let hz = [500.0, 1100.0, 1900.0];
    // the noises of the three add up: 4.8 dB more than that of one, so -9 dB each
    let mut audio: Vec<f32> = Vec::new();
    for (i, hz) in hz.into_iter().enumerate() {
        let own = tone(&reference, 22.0 + 4.0 * i as f64, -4.2, 7 + i as u64, hz);
        audio.resize(audio.len().max(own.len()), 0.0);
        audio.iter_mut().zip(own).for_each(|(a, x)| *a += x / 3.0);
    }
    let run = |second| {
        let mut cfg = config("models/cw-v1-s-v7", second);
        cfg.mode = Mode::Multi { max_channels: 4 };
        waits(cfg, &audio)
    };
    let ((late, whole), (soon, parts)) = (run(opinion(0)), run(in_parts()));
    let longest = |w: &[f64]| w.iter().copied().fold(0.0, f64::max);
    assert!(longest(&late) > 15.0, "{}", longest(&late));
    assert!(longest(&soon) < 12.0, "{}", longest(&soon));
    let opened = |e: &EngineEvent| match e {
        EngineEvent::ChannelOpened {
            channel,
            freq_hz,
            time_s,
        } => Some((*channel, *freq_hz, *time_s)),
        _ => None,
    };
    let channels: Vec<_> = parts.iter().filter_map(opened).collect();
    assert_eq!(channels.len(), 3);
    // the parts change neither the channels nor the first reading
    let of_whole: Vec<_> = whole.iter().filter_map(opened).collect();
    assert_eq!(format!("{channels:?}"), format!("{of_whole:?}"));
    for (id, freq_hz, _) in channels {
        let (own, old) = (of_channel(&parts, id), of_channel(&whole, id));
        assert_eq!(chars(&own), chars(&old), "{freq_hz} Hz");
        let count = |ev: &[EngineEvent]| revisions(ev).len();
        assert!(count(&own) > count(&old), "{freq_hz} Hz");
        // nothing comes twice, out of order or not at all ([`final_text`] looks at the order)
        assert_eq!(shown(&own).trim(), shown(&old).trim(), "{freq_hz} Hz");
        let (text, _) = final_text(&own);
        let text = cw_core::decoder::chars_to_string(&text);
        assert_eq!(text.trim(), shown(&own).trim(), "{freq_hz} Hz");
        let mut last = f64::NEG_INFINITY;
        for e in &own {
            if let EngineEvent::Revision { t_start, t_end, .. } = e {
                assert!(*t_start > last, "{freq_hz} Hz: {t_start} after {last}");
                last = *t_end;
            }
        }
    }
}

/// The sound of [`TEXT`] twice, and another station `hz` above it that sends all the time; its tone wavers by this much (Hz) every second.
fn sound_of_two(hz: f64, wavers_hz: f64) -> Vec<f32> {
    let ours = sound(&[TEXT; 2].join(" = "), 22.0, 3.0, 7);
    let theirs = ["UR RST 5NN QTH LONDON NAME JOHN"; 3].join(" ");
    let theirs = sound(&theirs, 26.0, 60.0, 8);
    // the second one is moved: 600 Hz sampled a little more slowly, or faster
    let turn = 2.0 * std::f64::consts::PI / 8000.0;
    let at = |n: usize| {
        let wavers = wavers_hz / turn * (turn * n as f64).sin();
        let x = (n as f64 * (600.0 + hz) + wavers).max(0.0) / 600.0;
        let (i, part) = (x as usize, x.fract() as f32);
        let [a, b] = [i, i + 1].map(|i| theirs.get(i).copied().unwrap_or(0.0));
        a + part * (b - a)
    };
    let moved = (0..ours.len()).map(at);
    ours.iter().zip(moved).map(|(x, y)| x + 0.7 * y).collect()
}

/// The settings for one station, which may have another one close to it.
fn one_station(on: bool) -> Option<SecondOpinion> {
    in_parts().map(|s| SecondOpinion {
        one_station: on,
        ..s
    })
}

/// T67.56: the other station is taken out, and the second opinion reads ours; the first reading is the same as without that.
#[test]
fn another_station_close_to_ours_is_taken_out_of_the_sound() {
    let v7 = "models/cw-v1-s-v7";
    for hz in [25.0, -14.0] {
        let audio = sound_of_two(hz, 0.0);
        let [on, off] = [true, false].map(|on| waits(config(v7, one_station(on)), &audio).1);
        assert_eq!(chars(&on), chars(&off), "{hz} Hz");
        let wrong = |ev: &[EngineEvent]| {
            let mut wrong = cw_core::score::CerAccum::default();
            wrong.add(&[TEXT; 2].join(" = "), &shown(ev));
            wrong.errors
        };
        let first = chars(&on);
        let mut raw = cw_core::score::CerAccum::default();
        let sent = [TEXT; 2].join(" = ");
        raw.add(&sent, &cw_core::decoder::chars_to_string(&first));
        assert!(
            raw.errors >= 10 && wrong(&off) >= 15,
            "{hz} Hz: {} {}",
            raw.errors,
            wrong(&off)
        );
        // when ours is over, the other one goes on
        assert!(shown(&on).starts_with(&sent), "{hz} Hz: {}", shown(&on));
        assert!(revisions(&on).iter().any(|r| r.2));
    }
}

/// Every event with all it says, kind by kind and in order within a kind: whether a callsign comes just before or just after a final text of the
/// same block depends on which call finds the search ready, so on the load of the machine.
fn by_kind(ev: &[EngineEvent]) -> Vec<String> {
    let mut all: Vec<String> = ev.iter().map(|e| format!("{e:?}")).collect();
    let kind = |s: &str| s.split([' ', '(']).next().unwrap_or_default().to_string();
    all.sort_by_key(|s| kind(s));
    all
}

#[test]
fn where_another_station_sends_close_to_ours_the_first_reading_stays() {
    // its tone wavers, so it is not clear enough to be taken out
    let audio = sound_of_two(25.0, 12.0);
    let one = one_station;
    let v7 = "models/cw-v1-s-v7";
    let seconds = |cfg| {
        let ev = waits(cfg, &audio).1;
        let n = revisions(&ev).iter().filter(|r| r.2).count();
        (n, ev)
    };
    let (before, with) = seconds(config(v7, one(false)));
    let (now, ev) = seconds(config(v7, one(true)));
    assert!(before >= 2, "{before}");
    assert_eq!(now, 0);
    // what the network was not sure of is as unsure in the final text as it was; the second opinion would make it certain
    let raw = chars(&ev);
    let unsure = |ev: &[EngineEvent]| {
        let is_unsure = |c: &&DecodedChar| c.token != SPACE && c.confidence < 0.7;
        final_text(ev).0.iter().filter(is_unsure).count()
    };
    assert!(unsure(&ev) >= 3, "{}", unsure(&ev));
    assert!(unsure(&ev) > unsure(&with), "{}", unsure(&with));
    let mut same = 0;
    for c in &final_text(&ev).0 {
        let is_it = |r: &&DecodedChar| (r.time_s - c.time_s).abs() < 1e-6 && r.token == c.token;
        if let Some(r) = raw.iter().find(is_it) {
            assert!((r.confidence - c.confidence).abs() < 1e-6, "{r:?} {c:?}");
            same += 1;
        }
    }
    assert!(2 * same > raw.len(), "{same} of {}", raw.len());
    // a station alone is read as before
    let alone = sound(TEXT, 22.0, -9.0, 7);
    let [on, off] = [true, false].map(|on| waits(config(v7, one(on)), &alone).1);
    assert_eq!(by_kind(&on), by_kind(&off));
    // with several stations the switch does nothing
    let [on, off] = [true, false].map(|on| {
        let mut cfg = config(v7, one(on));
        cfg.mode = Mode::Multi { max_channels: 2 };
        waits(cfg, &audio).1
    });
    assert_eq!(by_kind(&on), by_kind(&off));
}

/// Two stations that send at the same time, at 500 and 1100 Hz.
fn two_stations(texts: [&str; 2], wpm: f64, snr_db: f64) -> Vec<f32> {
    let mut audio: Vec<f32> = Vec::new();
    for (i, text) in texts.into_iter().enumerate() {
        let own = tone(text, wpm, snr_db, 7 + i as u64, 500.0 + 600.0 * i as f64);
        audio.resize(audio.len().max(own.len()), 0.0);
        audio.iter_mut().zip(own).for_each(|(a, x)| *a += x / 2.0);
    }
    audio
}

fn many(second: Option<SecondOpinion>, talk: bool) -> EngineConfig {
    let mut cfg = config("models/cw-v1-s-v7", second);
    cfg.mode = Mode::Multi { max_channels: 4 };
    if let Some(c) = cfg.context.as_mut().filter(|_| talk) {
        c.rolling = true;
        c.lm_path = root().join("models/lm-ragchew-open-v2.json");
        c.words_path = Some(root().join("databases/scowl-60.txt"));
        c.abbrev_path = Some(root().join("databases/cw-abbrev.txt"));
        if let Some(s) = &mut c.second {
            s.talk = true;
        }
    }
    cfg
}

/// T67.32: how many readings may run at once does not change what the channels get (SPEC §35), in a contest and in a conversation; the final text of
/// each is the one that is shown.
#[test]
fn the_text_of_several_channels_does_not_depend_on_the_turns() {
    let contest = [TEXT; 2].join(" = ");
    let contest = two_stations([&contest, &contest], 22.0, -6.0);
    const TALK: &str = "R R TNX FER CALL = UR RST 579 579 = NAME IS ADAM ADAM = QTH WARSAW = HW CPY ? DL1XYZ DE SP9ABC K";
    let talk = two_stations([TALK, TALK], 20.0, -5.0);
    for (audio, is_talk) in [(contest, false), (talk, true)] {
        let of = |at_once: usize| {
            let second = in_parts().map(|s| SecondOpinion { at_once, ..s });
            let (_, ev) = waits(many(second, is_talk), &audio);
            let opened = |e: &EngineEvent| match e {
                EngineEvent::ChannelOpened { channel, .. } => Some(*channel),
                _ => None,
            };
            let ids: Vec<u32> = ev.iter().filter_map(opened).collect();
            let own = ids.iter().map(|id| of_channel(&ev, *id));
            let texts = own.map(|ev| (chars(&ev), revisions(&ev), final_text(&ev), shown(&ev)));
            texts.collect::<Vec<_>>()
        };
        let all = of(0);
        assert_eq!(all.len(), 2, "conversation: {is_talk}");
        for (_, revs, (text, _), shown) in &all {
            assert!(revs.iter().any(|r| r.2), "{revs:?}");
            assert_eq!(cw_core::decoder::chars_to_string(text).trim(), shown.trim());
        }
        for at_once in [1, 2, 4] {
            assert_eq!(of(at_once), all, "{at_once}, conversation: {is_talk}");
        }
    }
}

/// T67.32: Stop, another mode and a turn of the dial come in the middle of a part: every channel ends with the final text of all that it has shown, and
/// the next mode begins anew.
#[test]
fn what_ends_in_the_middle_of_a_part_has_its_final_text() {
    let reference = [TEXT; 2].join(" = ");
    let audio = two_stations([&reference, &reference], 22.0, -6.0);
    let single = Mode::Fixed { freq_hz: 500.0 };
    for what in ["stop", "mode", "dial"] {
        let mut e = Engine::new(many(in_parts(), false)).unwrap();
        let mut ev = Vec::new();
        // 10.0 s: the first parts are over, the next ones are not
        for (i, b) in audio.chunks(800).enumerate() {
            if i == 100 {
                match what {
                    "stop" => break,
                    "mode" => e.set_mode(single.clone(), &mut ev),
                    _ => {
                        e.turn_dial(1.0, &mut ev);
                    }
                }
            }
            e.push_audio(b, &mut ev);
        }
        e.finish(&mut ev);
        let opened = |e: &EngineEvent| match e {
            EngineEvent::ChannelOpened { channel, .. } => Some(*channel),
            _ => None,
        };
        let ids: Vec<u32> = ev.iter().filter_map(opened).collect();
        assert_eq!(ids.len(), if what == "mode" { 3 } else { 2 }, "{what}");
        for id in ids {
            let own = of_channel(&ev, id);
            let (text, _) = final_text(&own);
            let text = cw_core::decoder::chars_to_string(&text);
            assert!(text.contains("CQ TEST DE SP9"), "{what}: {text}");
            assert_eq!(text.trim(), shown(&own).trim(), "{what}");
        }
    }
}

#[test]
fn the_parts_of_a_long_transmission_are_read_one_by_one() {
    let reference = [TEXT; 3].join(" = ");
    for (wpm, seed) in [(22.0, 7), (32.0, 2), (32.0, 7)] {
        let audio = sound(&reference, wpm, -9.0, seed);
        let ev = run_in_parts(config("models/cw-v1-s-v7", opinion(0)), &audio);
        let read = revisions(&ev).iter().filter(|r| r.2).count();
        assert!(read > 3, "{wpm} WPM: {read} parts were read again");
        // where one part ends and the next begins no character comes twice and none is lost
        assert_eq!(shown(&ev), reference, "{wpm} WPM");
        // nor in the final text, whose cuts lie inside of the transmission
        let (text, calls) = final_text(&ev);
        let text = cw_core::decoder::chars_to_string(&text);
        assert_eq!(text.trim(), reference, "{wpm} WPM");
        assert_eq!(calls.last(), Some(&("SP9ABC".to_string(), 6)), "{wpm} WPM");
    }
}

/// The settings of a conversation: the context revises while a transmission goes on, with the words and the language model of conversations.
fn talk(second: Option<SecondOpinion>) -> EngineConfig {
    let list = |name: &str| Some(root().join("databases").join(name));
    let mut cfg = config("models/cw-v1-s-v7", second);
    let lm = root().join("models").join(cw_engine::ROLLING_LM_FILE);
    let (words, abbrev) = (list("scowl-60.txt"), list("cw-abbrev.txt"));
    cfg.context = cfg
        .context
        .map(|c| cw_engine::rolling_context(c, lm, words, abbrev));
    cfg
}

/// In a conversation the sound of what the network is sure of is read again too, for the gaps of a hand; a machine is left to the network.
#[test]
fn a_conversation_by_hand_is_put_right_in_its_gaps() {
    const TALK: &str =
        "MY RIG IS A KIT ES THE ANTENNA IS A LONG WIRE IN THE GARDEN = THE WEATHER IS COLD";
    let fist = sample_fist(FistKind::Straight, 20.0, &mut Rng::from_seed(3));
    let audio = keyed_by(fist, TALK, 12.0, 3);
    let without = shown(&run_in_parts(talk(None), &audio));
    assert!(without != TALK && without.len() > 70, "{without}");
    let ev = run_in_parts(talk(opinion(0)), &audio);
    assert_eq!(shown(&ev), TALK);
    let by_machine = run_in_parts(talk(opinion(0)), &sound(TALK, 20.0, 12.0, 3));
    assert_eq!(shown(&by_machine), TALK);
    assert!(revisions(&by_machine).iter().all(|r| !r.2));
}

/// `text` without its double spaces and those at its ends.
fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words of the raw text with the revisions in it, put together without the engine: a revision takes the place of the characters between its two
/// times. A word ends where a revision took a text away, and where the network wrote nothing for 1.5 s (a transmission ends) while the key was up for 1 s:
/// `begins` are the times of the signs that follow such a pause of the key.
fn put_together(ev: &[EngineEvent], begins: &[f64]) -> String {
    const EPS: f64 = 1e-6;
    let raw = chars(ev);
    let mut parts: Vec<(f64, String)> = Vec::new();
    let mut revised: Vec<(f64, f64)> = Vec::new();
    for e in ev {
        if let EngineEvent::Revision {
            t_start,
            t_end,
            ctx,
            ..
        } = e
        {
            revised.push((t_start - EPS, t_end + EPS));
            let text = if ctx.is_empty() { " " } else { ctx };
            parts.push((*t_start, text.to_string()));
        }
    }
    let is_raw = |c: &&DecodedChar| !revised.iter().any(|r| (r.0..=r.1).contains(&c.time_s));
    let own = |c: &DecodedChar| (c.time_s, cw_core::token::decode(&[c.token]));
    parts.extend(raw.iter().filter(is_raw).map(own));
    // a character takes the network a frame or some, and only then its silence begins
    let silent = |w: &&[DecodedChar]| w[1].time_s - w[0].time_s > 1.55;
    let ends = |t: &&f64| {
        let around = |w: &[DecodedChar]| w[0].time_s < **t && **t < w[1].time_s;
        raw.windows(2).filter(silent).any(around)
    };
    parts.extend(begins.iter().filter(ends).map(|t| (*t, " ".to_string())));
    parts.sort_by(|a, b| a.0.total_cmp(&b.0));
    words(&parts.into_iter().map(|p| p.1).collect::<String>())
}

/// How many revisions of the second opinion changed a text of which the network was sure.
fn sure_and_changed(ev: &[EngineEvent]) -> usize {
    let raw = chars(ev);
    let is_one = |e: &&EngineEvent| match e {
        EngineEvent::Revision {
            t_start,
            t_end,
            raw: had,
            ctx,
            second: true,
            ..
        } => {
            let own = |c: &&DecodedChar| {
                c.token != SPACE && c.time_s >= t_start - 1e-6 && c.time_s <= t_end + 1e-6
            };
            let conf: Vec<f64> = (raw.iter().filter(own))
                .map(|c| f64::from(c.confidence))
                .collect();
            let mean = conf.iter().sum::<f64>() / conf.len().max(1) as f64;
            cw_decode::second::is_sure(mean) && had != ctx
        }
        _ => false,
    };
    ev.iter().filter(is_one).count()
}

/// Checks the final text of these transmissions (three at most), each by another hand at about `wpm`, with a silence of `silence_s` between them: it is the
/// raw text with the revisions in it, whether the readings keep up with the sound or come late. Returns how many texts of which the network was sure
/// were changed.
fn check_conversation(
    overs: &[&str],
    kind: FistKind,
    wpm: f64,
    snr_db: f64,
    silence_s: f64,
    seed: u64,
) -> usize {
    let mut rng = Rng::from_seed(seed);
    let (mut audio, mut marks): (Vec<f32>, Vec<Mark>) = (Vec::new(), Vec::new());
    for (text, faster) in overs.iter().zip([0.0, 4.0, 2.0]) {
        let fist = sample_fist(kind, wpm + faster, &mut rng);
        // the noise after one text and before the next lasts 5 s
        let end = audio.len();
        audio.truncate(end.saturating_sub(((5.0 - silence_s) * 8000.0) as usize));
        let from_s = audio.len() as f64 / 8000.0;
        let (sound, keyed) = clip(fist, text, snr_db, seed);
        audio.extend(sound);
        marks.extend(keyed.iter().map(|m| Mark {
            t_on: from_s + m.t_on,
            t_off: from_s + m.t_off,
        }));
    }
    let paused = |w: &&[Mark]| w[1].t_on - w[0].t_off >= 1.0;
    let begins: Vec<f64> = marks.windows(2).filter(paused).map(|w| w[1].t_on).collect();
    let what = format!("{kind:?} {wpm} WPM {snr_db} dB {silence_s} s, seed {seed}");
    let check = |ev: &[EngineEvent]| {
        let text = cw_core::decoder::chars_to_string(&final_text(ev).0);
        assert_eq!(words(&text), put_together(ev, &begins), "{what}");
        // one space between two words, also between two transmissions
        assert!(!text.contains("  ") && !text.starts_with(' '), "{text:?}");
    };
    let ev = run_in_parts(talk(opinion(0)), &audio);
    check(&ev);
    // all of the sound at once: a reading comes after the horizon or gets no turn, and then the text of the network stays
    check(&run(talk(opinion(1)), &[&audio]));
    sure_and_changed(&ev)
}

/// In a conversation by hand nearly every part of a transmission is read a second time, also those of which the network is sure, and there the words
/// begin and end elsewhere. The final text follows.
#[test]
fn the_final_text_of_a_conversation_by_hand_is_the_raw_one_with_its_revisions() {
    const TALK: [&str; 3] = [
        "NAME HR IS JAN JAN ES QTH IS KRAKOW KRAKOW = HW CPY? K",
        "R R FB",
        "MY RIG IS A KIT ES THE ANTENNA IS A LONG WIRE = 73 SK",
    ];
    // the `9` of a slow station takes longer than the silence that ends a transmission: that ends no word, and a long pause of the hand does
    const SLOW: [&str; 2] = ["TNX FER CALL = DE SP9ABC K", "R 73 DE SP9ABC SK"];
    assert!(check_conversation(&TALK, FistKind::Bug, 24.0, 12.0, 2.0, 6) > 0);
    assert!(check_conversation(&SLOW, FistKind::Straight, 13.0, 0.0, 3.0, 7) > 0);
}

#[test]
fn a_cut_in_the_sound_leaves_the_text_of_the_network() {
    let audio = sound(TEXT, 22.0, 10.0, 8);
    // the tiny network is sure of nothing, so without a cut every transmission is read again
    let tiny = |cut: bool| {
        let mut e = Engine::new(config("testdata/model-tiny", opinion(0))).unwrap();
        let mut ev = Vec::new();
        for b in audio.chunks(4000) {
            e.push_audio(b, &mut ev);
            if cut {
                e.cut_sound();
            }
        }
        e.finish(&mut ev);
        ev
    };
    assert!(revisions(&tiny(false)).iter().any(|r| r.2));
    assert!(revisions(&tiny(true)).iter().all(|r| !r.2));
    // the dial of the radio cuts it as well, turned by hand or retuned from elsewhere
    for by_hand in [true, false] {
        let mut e = Engine::new(config("testdata/model-tiny", opinion(0))).unwrap();
        let mut ev = Vec::new();
        for b in audio.chunks(4000) {
            e.push_audio(b, &mut ev);
            if by_hand {
                e.turn_dial(1.0, &mut ev);
            } else {
                e.shift_tracks(1.0);
            }
        }
        e.finish(&mut ev);
        assert!(revisions(&ev).iter().all(|r| !r.2), "by hand: {by_hand}");
    }
}

/// The sound that a channel keeps for the second opinion counts as memory of the engine, and silence does not pile it up.
#[test]
fn the_sound_of_a_silence_is_not_kept() {
    let minute = cw_testkit::noise(0.01, 60 * 8000, 3);
    let most = |second, minutes: usize| {
        let mut e = Engine::new(config("models/cw-v1-s-v7", second)).unwrap();
        let mut ev = Vec::new();
        let mut most = 0;
        for b in (0..minutes).flat_map(|_| minute.chunks(4096)) {
            e.push_audio(b, &mut ev);
            most = most.max(e.debug_buffer_bytes());
        }
        assert!(chars(&ev).is_empty(), "nobody sends");
        most
    };
    let (plain, one, three) = (most(None, 1), most(opinion(0), 1), most(opinion(0), 3));
    assert!(plain < one && one < plain + 1_000_000, "{plain} {one}");
    assert_eq!(one, three);
}

#[test]
fn a_missing_character_model_is_named_and_the_classic_decoder_needs_none() {
    let missing = Some(SecondOpinion {
        lm_path: "no/such/lm.json".into(),
        at_once: 0,
        talk: false,
        in_parts: false,
        later_sound: false,
        one_station: false,
        foreign: None,
    });
    match Engine::new(config("testdata/model-tiny", missing.clone())).err() {
        Some(EngineError::Context(m)) => assert!(m.contains("no/such/lm.json"), "{m}"),
        other => panic!("{other:?}"),
    }
    let mut cfg = config("testdata/model-tiny", missing);
    cfg.decoder = DecoderKind::Classic;
    let audio = sound(TEXT, 22.0, 15.0, 9);
    assert!(revisions(&run(cfg, &[&audio])).is_empty());
}

/// How the reading ends.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ends {
    Sound,
    Here,
    Mode,
}

fn read_until(cfg: &EngineConfig, audio: &[f32], ends: Ends) -> Vec<EngineEvent> {
    let mut e = Engine::new(cfg.clone()).unwrap();
    let mut ev = Vec::new();
    for b in blocks(audio) {
        e.push_audio(b, &mut ev);
    }
    match ends {
        Ends::Sound => {}
        Ends::Here => e.end_here(),
        Ends::Mode => {
            e.end_here();
            e.set_mode(Mode::Fixed { freq_hz: 900.0 }, &mut ev);
        }
    }
    e.finish(&mut ev);
    ev
}

/// T67.50 nr 3: `SP9ABC` that the program cut stood on the list as `SP9AB`.
#[test]
fn a_word_that_the_program_cuts_is_no_callsign_and_its_text_stays() {
    let (audio, marks) = clip(Fist::machine(22.0), "CQ TEST DE SP9ABC", 25.0, 3);
    let end = marks.last().unwrap().t_off;
    let calls = |ev: &[EngineEvent]| -> Vec<String> {
        let mut out = Vec::new();
        for e in ev {
            match e {
                EngineEvent::CallCandidate(c) => out.push(c.text.clone()),
                EngineEvent::FinalText { calls, .. } => {
                    out.extend(calls.iter().map(|c| c.text.clone()));
                }
                _ => {}
            }
        }
        out
    };
    let mut wrong_before = 0;
    // a change of the mode gives no last letter for about half a second after its last element: what is there is `SP9AB`
    for wpm in [22.0, 28.0, 35.0] {
        let (audio, marks) = clip(Fist::machine(wpm), "CQ TEST DE SP9ABC", 25.0, 3);
        let end = marks.last().unwrap().t_off;
        for second in [None, opinion(4)] {
            let cfg = config("models/cw-v1-s-v7", second);
            for after in 0..=15 {
                let upto = ((end + 0.04 * f64::from(after)) * 8000.0) as usize;
                for ends in [Ends::Mode, Ends::Here] {
                    let calls = calls(&read_until(&cfg, &audio[..upto], ends));
                    let whole = calls.iter().all(|c| c == "SP9ABC");
                    assert!(whole, "{wpm} WPM, {after}, {ends:?}: {calls:?}");
                    // from a word gap on the end of the program's reading loses nothing
                    if ends == Ends::Here && 0.04 * f64::from(after) > 8.5 * 1.2 / wpm {
                        assert!(
                            !calls.is_empty(),
                            "{wpm} WPM, {after}: the callsign is lost"
                        );
                    }
                }
            }
        }
    }
    for second in [None, opinion(4)] {
        let cfg = config("models/cw-v1-s-v7", second);
        for back in (0..22).step_by(3) {
            // from the end of the last element back through the callsign
            let upto = ((end - 0.1 * f64::from(back)) * 8000.0) as usize;
            let sound = read_until(&cfg, &audio[..upto], Ends::Sound);
            let here = read_until(&cfg, &audio[..upto], Ends::Here);
            assert_eq!(chars(&sound), chars(&here), "the text stays, {back}");
            assert_eq!(revisions(&sound), revisions(&here), "{back}");
            wrong_before += usize::from(!calls(&sound).is_empty());
            for ends in [Ends::Here, Ends::Mode] {
                let ev = read_until(&cfg, &audio[..upto], ends);
                assert_eq!(calls(&ev), Vec::<String>::new(), "{ends:?} {back}");
            }
            assert!(!sound
                .iter()
                .any(|e| matches!(e, EngineEvent::WordCut { .. })));
        }
        // the station has ended its word: it counts, whoever ends the reading
        let upto = ((end + 1.0) * 8000.0) as usize;
        for ends in [Ends::Sound, Ends::Here, Ends::Mode] {
            let ev = read_until(&cfg, &audio[..upto], ends);
            assert!(calls(&ev).contains(&"SP9ABC".to_string()), "{ends:?}");
        }
    }
    assert!(
        wrong_before >= 10,
        "the test must hear cut callsigns: {wrong_before}"
    );
}

/// The callsigns that `ev` names, raw and final.
fn named(ev: &[EngineEvent]) -> Vec<String> {
    let of = |e: &EngineEvent| match e {
        EngineEvent::CallCandidate(c) => vec![c.text.clone()],
        EngineEvent::FinalText { calls, .. } => calls.iter().map(|c| c.text.clone()).collect(),
        _ => vec![],
    };
    ev.iter().flat_map(of).collect()
}

/// How many letters the first word has whose beginning the program did not hear (0: it is whole).
fn letters_without_a_beginning(ev: &[EngineEvent]) -> usize {
    let start = |e: &&EngineEvent| matches!(e, EngineEvent::WordCut { start: true, .. });
    ev.iter().filter(start).count().saturating_sub(1)
}

/// T67.69: `SP9ABC` whose first letter was sent before the Start or before the sound of a channel of "Wiele" stood on the list as `P9ABC`.
#[test]
fn a_first_word_without_its_beginning_is_no_callsign_and_its_text_stays() {
    for wpm in [18.0, 25.0, 35.0] {
        let dot = 1.2 / wpm;
        let (audio, marks) = clip(Fist::machine(wpm), "SP9ABC TEST DE DL1XYZ TEST", 25.0, 3);
        let from = |t: f64| &audio[(t * 8000.0) as usize..];
        for second in [None, opinion(4)] {
            let mut cfg = config("models/cw-v1-s-v7", second);
            // the letter S is three dots: cut in it, and in the space after it
            for at in [marks[1].t_on + 0.5 * dot, marks[2].t_off + 1.5 * dot] {
                let ev = read_until(&cfg, from(at), Ends::Sound);
                let tokens: Vec<u8> = chars(&ev).iter().map(|c| c.token).collect();
                let text = cw_core::token::decode(&tokens);
                assert!(text.contains("P9ABC"), "the text stays: {text}");
                assert!(letters_without_a_beginning(&ev) >= 5, "{wpm} WPM: {text}");
                let calls = named(&ev);
                assert!(calls.contains(&"DL1XYZ".to_string()), "{calls:?}");
                assert!(calls.iter().all(|c| c == "DL1XYZ"), "{wpm} WPM: {calls:?}");
            }
            // a clear gap before it: the word is whole, though it is the first
            let ev = read_until(&cfg, from(marks[0].t_on - 9.0 * dot), Ends::Sound);
            assert_eq!(letters_without_a_beginning(&ev), 0, "{wpm} WPM");
            assert!(named(&ev).contains(&"SP9ABC".to_string()));
            // both ends of the same word are missing
            let end = (marks[19].t_off * 8000.0) as usize; // in the letter C
            let first = ((marks[1].t_on + 0.5 * dot) * 8000.0) as usize;
            let ev = read_until(&cfg, &audio[first..end], Ends::Mode);
            assert_eq!(named(&ev), Vec::<String>::new(), "{wpm} WPM");
            // "Jeden" to "Wiele" two seconds after the middle of the first letter
            cfg.mode = Mode::Multi { max_channels: 4 };
            let mut e = Engine::new(EngineConfig {
                mode: Mode::Fixed { freq_hz: 900.0 },
                ..cfg.clone()
            })
            .unwrap();
            let mut ev = Vec::new();
            let change = ((marks[1].t_on + 0.5 * dot + 2.0) * 8000.0) as usize;
            for b in blocks(&audio[..change]) {
                e.push_audio(b, &mut ev);
            }
            ev.clear();
            e.end_here();
            e.set_mode(cfg.mode.clone(), &mut ev);
            for b in blocks(&audio[change..]) {
                e.push_audio(b, &mut ev);
            }
            e.finish(&mut ev);
            let calls = named(&ev);
            assert!(calls.contains(&"DL1XYZ".to_string()), "{calls:?}");
            assert!(calls.iter().all(|c| c == "DL1XYZ"), "{wpm} WPM: {calls:?}");
        }
    }
}

/// A slow hand waits inside its callsign: the text, the final text and the callsigns have it whole and once, also when the pause has ended a transmission (the last of the three). Without the list of
/// the stations on the air nothing is put together.
#[test]
fn a_callsign_that_a_slow_hand_cuts_is_one_in_the_text_and_in_the_final_text() {
    let list = b"# Test, 1 May to 2 June 2026.\n* 1\nK1ABC 40\nK9XYZ 40\n";
    for (pause_s, snr_db) in [(1.0, 12.0), (1.15, 12.0), (1.15, -3.0)] {
        let hand = |text: &str| {
            let (audio, marks) = clip(
                sample_fist(FistKind::Paddle, 18.0, &mut Rng::from_seed(5)),
                text,
                snr_db,
                5,
            );
            let at = |s: f64| (s * 8000.0) as usize;
            let on_air = at(marks[0].t_on)..at(marks[marks.len() - 1].t_off + pause_s);
            (audio, on_air)
        };
        let (first, of_first) = hand("DE K9");
        let (second, of_second) = hand("XYZ K9XYZ =");
        let audio = [&first[..of_first.end], &second[of_second.start..]].concat();
        let read = |cfg: EngineConfig| {
            let ev = run_in_parts(cfg, &audio);
            let (chars, calls) = final_text(&ev);
            let text = words(&cw_core::decoder::chars_to_string(&chars));
            let calls: Vec<String> = calls.into_iter().map(|c| c.0).collect();
            (words(&shown(&ev)), text, calls)
        };
        let cfg = talk(in_parts());
        let (on_screen, text, calls) = read(with_list(&cfg, "slow", list));
        let want = "DE K9XYZ K9XYZ =";
        assert_eq!(
            (on_screen.as_str(), text.as_str()),
            (want, want),
            "{pause_s} {snr_db}"
        );
        assert!(
            calls.iter().all(|c| c == "K9XYZ") && !calls.is_empty(),
            "{calls:?}"
        );
        // on the screen a silence without a space is no gap today
        let (_, text, _) = read(cfg);
        assert_eq!(text, "DE K9 XYZ K9XYZ =");
    }
}

/// Where the rules of T67.73b and T67.74 meet: a slow hand cuts a callsign that was given before, and one letter of the rest is read wrong. The text
/// before it is long enough to be cut into segments. Nothing is lost and the text comes once, whether the program repairs the callsign or leaves it.
#[test]
fn a_given_callsign_that_is_cut_and_has_a_wrong_letter_loses_nothing() {
    const BEFORE: &str = "K1ABC DE K9XYZ K9XYZ = MY NAME IS JOHN AND THE RIG HERE IS A SMALL KIT =";
    let list = b"# Test, 1 May to 2 June 2026.\n* 1\nK1ABC 40\nK9XYZ 40\n";
    let hand = |text: &str, pause_s: f64| {
        let fist = sample_fist(FistKind::Paddle, 18.0, &mut Rng::from_seed(5));
        let (audio, marks) = clip(fist, text, 12.0, 5);
        let at = |s: f64| (s * 8000.0) as usize;
        let on_air = at(marks[0].t_on)..at(marks[marks.len() - 1].t_off + pause_s);
        (audio, on_air)
    };
    // the hand sends `head`, waits, and goes on with `rest`: the text on the screen and the final one, after BEFORE
    let read = |head: &str, rest: &str, pause_s: f64| {
        let (first, of_first) = hand(BEFORE, pause_s);
        let (second, of_second) = hand(head, pause_s);
        let (third, of_third) = hand(&format!("{rest} K9XYZ = K"), pause_s);
        let audio = [
            &first[..of_first.end],
            &second[of_second],
            &third[of_third.start..],
        ]
        .concat();
        let ev = run_in_parts(with_list(&talk(in_parts()), "rules5", list), &audio);
        let (chars, _) = final_text(&ev);
        let text = words(&cw_core::decoder::chars_to_string(&chars));
        let after = |t: &str| t.strip_prefix(BEFORE).map(str::trim).map(String::from);
        (after(&words(&shown(&ev))), after(&text))
    };
    let both = |t: &str| (Some(t.to_string()), Some(t.to_string()));
    // K9XYZ with G in place of Z, a dot more: after a short wait the callsign is put together and put right,
    assert_eq!(read("DE K9X", "YG", 0.6), both("DE K9XYZ K9XYZ = K"));
    // after a longer one it stays as it was heard
    assert_eq!(read("DE K9X", "YG", 1.0), both("DE K9X YG K9XYZ = K"));
    // The wrong letter alone after the wait. Today T67.73 completes `K9XY` and the G stays beside it, `K9XYZ G`: a fault, one letter that was
    // sent shows twice. Without that rule the text is as heard. Either way no word is lost.
    let (screen, text) = read("DE K9XY", "G", 1.0);
    assert_eq!(screen, text);
    let text = text.unwrap_or_default();
    assert!(
        ["DE K9XY G K9XYZ = K", "DE K9XYZ G K9XYZ = K"].contains(&text.as_str()),
        "{text}"
    );
}

/// T67.70 d: with `* 0` in the list a callsign that only `MASTER.SCP` has is unknown to both readings, and its status still says that it is known.
#[test]
fn a_callsign_that_nobody_heard_is_not_expected_but_still_known() {
    let only = cw_testkit::temp_dir().join("cw-second-scp-one.txt");
    std::fs::write(&only, "SP9ABC\n").unwrap();
    // a clip for each reading in which the book decides about a callsign: with both readings, and with the first alone
    let clip = |seed| sound("CQ CQ DE DL1XYZ DL1XYZ K", 24.0, -9.0, seed);
    for (second, seed) in [(opinion(0), 4), (None, 15)] {
        let audio = clip(seed);
        // [`book`] has DL1XYZ, which the lists here do not
        let cfg = config("models/cw-v1-s-v7", second.clone());
        let zero = with_list(&cfg, "zero", b"* 0\nSP9ABC 40\n");
        let twenty = with_list(&cfg, "twenty", b"* 20\nSP9ABC 40\n");
        let mut without = zero.clone();
        without.context.as_mut().unwrap().scp_path = Some(only.clone());
        let read = |c: &EngineConfig| {
            let ev = run(c.clone(), &[&audio]);
            let last = second.is_some().then(|| final_text(&ev).0);
            let last = last.map(|c| cw_core::decoder::chars_to_string(&c));
            (shown(&ev), last)
        };
        assert_eq!(read(&zero), read(&without));
        assert_ne!(read(&zero), read(&twenty));
        let exact = |c: &cw_lang::CallCandidate| {
            c.text == "DL1XYZ" && c.status == cw_lang::calltracker::CallStatus::Exact
        };
        let known = |c: &EngineConfig| {
            run(c.clone(), &[&audio]).iter().any(|e| match e {
                EngineEvent::CallCandidate(c) => exact(c),
                _ => false,
            })
        };
        assert!(known(&zero) && !known(&without));
    }
    // in a contest and with a DX station the callsign is expected: the list is not used there
    let contest = cw_engine::ContextProfile::Contest {
        exchange: cw_lang::ExchangeFormat::RstZone,
    };
    for profile in [contest, cw_engine::ContextProfile::Dx { dx_call: None }] {
        let audio = clip(4);
        let mut cfg = config("models/cw-v1-s-v7", opinion(0));
        cfg.context.as_mut().unwrap().profile = profile;
        let with = with_list(&cfg, "area", b"* 0\nSP9ABC 40\n");
        let bits = |c: &EngineConfig| format!("{:?}", run(c.clone(), &[&audio]));
        assert_eq!(bits(&cfg), bits(&with));
    }
}
