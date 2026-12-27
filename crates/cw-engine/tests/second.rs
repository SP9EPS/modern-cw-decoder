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
use std::sync::OnceLock;

const TEXT: &str = "CQ TEST DE SP9ABC SP9ABC TEST";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A callsign book with the station of [`TEXT`] in it, written once for all the tests.
fn book() -> PathBuf {
    static BOOK: OnceLock<PathBuf> = OnceLock::new();
    let write = || {
        let path = std::env::temp_dir().join(format!("cw-second-scp-{}.txt", std::process::id()));
        std::fs::write(&path, "# test\nSP9ABC\nDL1XYZ\n").unwrap();
        path
    };
    BOOK.get_or_init(write).clone()
}

fn sound(text: &str, wpm: f64, snr_db: f64, seed: u64) -> Vec<f32> {
    keyed_by(Fist::machine(wpm), text, snr_db, seed)
}

fn keyed_by(fist: Fist, text: &str, snr_db: f64, seed: u64) -> Vec<f32> {
    clip(fist, text, snr_db, seed).0
}

/// The sound of `text`, 2 s of noise before it and 3 s after it, and when the key was down.
fn clip(fist: Fist, text: &str, snr_db: f64, seed: u64) -> (Vec<f32>, Vec<Mark>) {
    let sc = Scenario {
        seed,
        lead_in_s: 2.0,
        lead_out_s: 3.0,
        min_content_s: 0.0,
        primary: Station {
            text: text.into(),
            fist,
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

/// The second opinion of a program that listens to one station.
fn in_parts() -> Option<SecondOpinion> {
    opinion(0).map(|s| SecondOpinion {
        in_parts: true,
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

#[test]
fn several_channels_read_whole_transmissions() {
    let audio = sound(TEXT, 22.0, -9.0, 7);
    let run = |second| {
        let mut cfg = config("models/cw-v1-s-v7", second);
        cfg.mode = Mode::Multi { max_channels: 2 };
        waits(cfg, &audio).1
    };
    let (whole, parts) = (run(opinion(0)), run(in_parts()));
    assert!(!revisions(&whole).is_empty());
    assert_eq!(format!("{parts:?}"), format!("{whole:?}"));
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
