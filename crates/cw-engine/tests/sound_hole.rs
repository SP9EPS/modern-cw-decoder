#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T44.43: the receiver went away in the middle of a word and came back (`Engine::sound_hole`). The text and its times are the same with the call and
//! without it, and the word that is cut there is no callsign; a word that was over, or that begins after the return, is one.

use cw_core::decoder::DecodedChar;
use cw_engine::{
    AudioSource, Command, ContextConfig, DecoderKind, Engine, EngineConfig, EngineEvent, Mode,
    PileupReader, SecondOpinion, Worker,
};
use cw_rtty::RttyConfig;
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{Scenario, Station};
use cw_sim::tx::TxParams;
use std::path::PathBuf;

const RATE: f64 = 8000.0;

fn root() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn cfg(decoder: DecoderKind, second: bool) -> EngineConfig {
    let opinion = SecondOpinion {
        lm_path: root().join("models").join(cw_engine::SECOND_LM_FILE),
        at_once: 1,
        talk: false,
        in_parts: false,
        later_sound: false,
        one_station: true,
        foreign: None,
    };
    EngineConfig {
        rtty: None,
        sample_rate: 8000,
        mode: Mode::Fixed { freq_hz: 600.0 },
        decoder,
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: second.then(|| ContextConfig {
            cty_path: None,
            lm_path: root().join("models/lm-v1.json"),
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
            second: Some(opinion),
        }),
    }
}

fn neural() -> DecoderKind {
    DecoderKind::Neural {
        model_dir: root().join("models/cw-v1-s-v7"),
    }
}

/// `text` at 25 WPM and 25 dB, and when each of its words begins and ends (its last element), seconds.
fn clip(text: &str) -> (Vec<f32>, Vec<(f64, f64)>) {
    let (audio, sent) = render(&Scenario {
        seed: 3,
        lead_in_s: 2.0,
        lead_out_s: 3.0,
        min_content_s: 0.0,
        primary: Station {
            text: text.into(),
            fist: Fist::machine(25.0),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: vec![],
        snr_db: 25.0,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    });
    let dot = 1.2 / 25.0;
    let mut words: Vec<(f64, f64)> = Vec::new();
    for m in &sent.marks {
        match words.last_mut().filter(|w| m.t_on - w.1 < 5.0 * dot) {
            Some(w) => w.1 = m.t_off,
            None => words.push((m.t_on, m.t_off)),
        }
    }
    assert_eq!(words.len(), text.split(' ').count());
    (audio, words)
}

/// The sound with the stretch `from` to `to` lost and 3 s of silence in its place, and the sample at which that begins.
fn holed(audio: &[f32], from: f64, to: f64) -> (Vec<f32>, usize) {
    let at = (from * RATE) as usize;
    let mut out = audio[..at].to_vec();
    out.extend(std::iter::repeat_n(0.0, 24_000));
    out.extend(&audio[(to * RATE) as usize..]);
    (out, at)
}

fn read(cfg: &EngineConfig, (audio, at): &(Vec<f32>, usize), told: bool) -> Vec<EngineEvent> {
    let mut e = Engine::new(cfg.clone()).unwrap();
    let mut ev = Vec::new();
    for b in audio[..*at].chunks(800) {
        e.push_audio(b, &mut ev);
    }
    if told {
        e.sound_hole(3.0);
    }
    for b in audio[*at..].chunks(800) {
        e.push_audio(b, &mut ev);
    }
    e.finish(&mut ev);
    ev
}

fn chars(ev: &[EngineEvent]) -> Vec<DecodedChar> {
    let of = |e: &EngineEvent| match e {
        EngineEvent::Char { ch, .. } => Some(ch.clone()),
        _ => None,
    };
    ev.iter().filter_map(of).collect()
}

/// The callsigns of the raw text or, with a second opinion, of the final one.
fn named(ev: &[EngineEvent], last: bool) -> Vec<String> {
    let of = |e: &EngineEvent| match e {
        EngineEvent::CallCandidate(c) if !last => vec![c.text.clone()],
        EngineEvent::FinalText { calls, .. } if last => {
            calls.iter().map(|c| c.text.clone()).collect()
        }
        _ => vec![],
    };
    ev.iter().flat_map(of).collect()
}

const TEXT: &str = "TEST SP9ABC TEST DE DL1XYZ TEST";

#[test]
fn a_callsign_that_the_hole_cut_is_none_and_the_text_stays() {
    let (audio, words) = clip(TEXT);
    let (first, second) = (words[1], words[4]);
    let (mut before, mut runs) = (0, 0);
    for (decoder, opinion) in [
        (neural(), false),
        (neural(), true),
        (DecoderKind::Classic, false),
    ] {
        let cfg = cfg(decoder, opinion);
        for (part, rest) in [(0.45, 0.15), (0.6, 0.25), (0.8, 0.35)] {
            let inside = |w: (f64, f64), part: f64| w.0 + part * (w.1 - w.0);
            // the end of the first callsign is lost, or the beginning of the second one
            for (from, to, piece, whole) in [
                (inside(first, part), words[2].0 - 0.2, "SP9", "DL1XYZ"),
                (words[3].1 + 0.2, inside(second, rest), "XYZ", "SP9ABC"),
            ] {
                let sound = holed(&audio, from, to);
                let (today, told) = (read(&cfg, &sound, false), read(&cfg, &sound, true));
                // (in the hole and after it the channel of the told engine hears noise, T44.46: the letters of well before it are those of the other)
                let early = |ev: &[EngineEvent]| {
                    let upto_s = sound.1 as f64 / RATE - 1.0;
                    let all = chars(ev).into_iter();
                    all.filter(|c| c.time_s < upto_s).collect::<Vec<_>>()
                };
                assert_eq!(early(&today), early(&told), "the letters before the hole");
                let is_piece =
                    |c: &String| c != whole && (c.starts_with(piece) || c.ends_with(&piece[1..]));
                before += usize::from(named(&today, opinion).iter().any(is_piece));
                let calls = named(&told, opinion);
                assert!(!calls.iter().any(is_piece), "{part} {piece}: {calls:?}");
                assert!(
                    calls.iter().any(|c| c == whole),
                    "{part} {whole}: {calls:?}"
                );
                runs += 1;
            }
        }
    }
    assert!(
        before >= runs / 3,
        "the test must hear pieces: {before} of {runs}"
    );
}

#[test]
fn a_hole_between_two_words_cuts_none_and_a_short_loss_is_no_hole() {
    let (audio, words) = clip(TEXT);
    // (the classic decoder may read a letter out of the silence, which is one)
    let cuts = |ev: &[EngineEvent], upto_s: f64| {
        let cut =
            |e: &&EngineEvent| matches!(e, EngineEvent::WordCut { time_s, .. } if *time_s < upto_s);
        ev.iter().filter(cut).count()
    };
    for decoder in [neural(), DecoderKind::Classic] {
        let cfg = cfg(decoder, false);
        // 6 dots after the first callsign, back 2 s before the word after it
        let mut sound = holed(&audio, words[1].1 + 6.0 * 0.048, words[2].0);
        let quiet = vec![0.0f32; 16_000];
        sound.0.splice(sound.1 + 24_000..sound.1 + 24_000, quiet);
        let ev = read(&cfg, &sound, true);
        assert_eq!(cuts(&ev, sound.1 as f64 / RATE + 0.35), 0);
        for whole in ["SP9ABC", "DL1XYZ"] {
            assert!(named(&ev, false).contains(&whole.to_string()));
        }
        // the same events byte for byte when the hole is as short as a dot
        let mut e = Engine::new(cfg.clone()).unwrap();
        let (mut with, mut without) = (Vec::new(), Vec::new());
        for b in audio.chunks(800) {
            e.sound_hole(cw_engine::hole::SHORT_HOLE_S);
            e.push_audio(b, &mut with);
        }
        e.finish(&mut with);
        let mut e = Engine::new(cfg).unwrap();
        for b in audio.chunks(800) {
            e.push_audio(b, &mut without);
        }
        e.finish(&mut without);
        assert_eq!(format!("{with:?}"), format!("{without:?}"));
    }
}

/// A source with one hole, which `read` does not cross.
struct Holed(Vec<f32>, usize, usize, bool);

impl AudioSource for Holed {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        self.3 |= self.2 == self.1;
        let end = if self.2 < self.1 {
            self.1
        } else {
            self.0.len()
        };
        let n = buf.len().min(end - self.2);
        buf[..n].copy_from_slice(&self.0[self.2..self.2 + n]);
        self.2 += n;
        n
    }
    fn is_finished(&self) -> bool {
        self.2 == self.0.len()
    }
    fn take_hole(&mut self) -> Option<f64> {
        std::mem::take(&mut self.3).then_some(3.0)
    }

    fn take_discontinuity(&mut self) -> bool {
        false
    }
}

#[test]
fn the_worker_asks_the_source_and_tells_the_engine() {
    let (audio, words) = clip(TEXT);
    let w = words[1];
    let (sound, at) = holed(&audio, w.0 + 0.6 * (w.1 - w.0), words[2].0 - 0.2);
    let cfg = cfg(DecoderKind::Classic, false);
    let source = Holed(sound.clone(), at, 0, false);
    let (worker, rx) = Worker::spawn(cfg, Box::new(source)).unwrap();
    let ev: Vec<EngineEvent> = rx.iter().collect();
    worker.send(Command::Stop);
    let cut = |e: &EngineEvent| matches!(e, EngineEvent::WordCut { start: false, time_s, .. } if *time_s < at as f64 / RATE + 0.1);
    assert!(ev.iter().any(cut));
    assert_eq!(named(&ev, false), ["DL1XYZ"]);
}

/// The callers of a DX station (FUNC3): the word that the hole cut is no caller, and its rest is none either.
#[test]
fn a_caller_that_the_hole_cut_is_none() {
    let (audio, words) = clip(TEXT);
    let w = words[1];
    let (sound, at) = holed(&audio, w.0 + 0.6 * (w.1 - w.0), words[2].0 - 0.2);
    let words_of = |told: bool| {
        let mode = Mode::Fixed { freq_hz: 1000.0 };
        let mut dx = Engine::new(EngineConfig {
            mode,
            ..cfg(neural(), false)
        })
        .unwrap();
        let mut slot = None;
        PileupReader::sync(&mut slot, true, &dx, 0.0).unwrap();
        let mut callers = slot.unwrap();
        let (mut ev, mut out) = (Vec::new(), Vec::new());
        for (from, part) in [(0, &sound[..at]), (at, &sound[at..])] {
            if told && from > 0 {
                dx.sound_hole(3.0);
                callers.sound_hole(3.0);
            }
            for b in part.chunks(800) {
                dx.push_audio(b, &mut ev);
                callers.push_audio(b, &dx, &mut out);
            }
        }
        out.into_iter().map(|w| w.word.text).collect::<Vec<_>>()
    };
    let (today, told) = (words_of(false), words_of(true));
    assert!(today.len() > 1, "a piece is heard: {today:?}");
    assert_eq!(told, ["DL1XYZ"]);
}

/// RTTY: the letters of the word at the hole, before it and after it, are cut, and those of the other words are not.
#[test]
fn a_word_of_rtty_that_the_hole_cut_is_told() {
    let text = "CQ TEST DE SP9ABC SP9ABC TEST DE DL1XYZ DL1XYZ K";
    let (audio, _) = cw_sim::rtty::render(&cw_sim::rtty::RttyScenario::clean(text, 1)).unwrap();
    let rtty = EngineConfig {
        rtty: Some(RttyConfig::default()),
        ..cfg(DecoderKind::Classic, false)
    };
    let whole = chars(&read(&rtty, &(audio.clone(), audio.len()), false));
    let read_text = |c: &[DecodedChar]| cw_core::decoder::chars_to_string(c);
    let n = read_text(&whole).find("P9ABC SP9ABC").unwrap();
    // from the middle of the first SP9ABC to the middle of the second one
    let sound = holed(&audio, whole[n + 2].time_s, whole[n + 9].time_s);
    let (today, told) = (read(&rtty, &sound, false), read(&rtty, &sound, true));
    assert_eq!(chars(&today), chars(&told));
    let cut_at = |start: bool| {
        let of = |e: &EngineEvent| match e {
            EngineEvent::WordCut {
                time_s, start: s, ..
            } if *s == start => Some(*time_s),
            _ => None,
        };
        told.iter().filter_map(of).collect::<Vec<_>>()
    };
    let (ends, starts) = (cut_at(false), cut_at(true));
    let (from, to) = (sound.1 as f64 / RATE, sound.1 as f64 / RATE + 3.0);
    assert!(!ends.is_empty() && ends.iter().all(|t| (from - 1.0..from + 0.2).contains(t)));
    assert!(!starts.is_empty() && starts.iter().all(|t| (to..to + 1.0).contains(t)));
    let silent = |e: &&EngineEvent| matches!(e, EngineEvent::WordCut { .. });
    assert_eq!(today.iter().filter(silent).count(), 0);
}

/// How many `WordCut` events follow each hole that is told of every `every_s` seconds, and what `sound_hole` answered; `holes` are their lengths.
fn cuts_after(audio: &[f32], every_s: f64, holes: &[f64]) -> Vec<(bool, usize)> {
    let mut e = Engine::new(cfg(neural(), false)).unwrap();
    let mut blocks = audio.chunks((every_s * RATE) as usize);
    let mut ev = Vec::new();
    e.push_audio(blocks.next().unwrap(), &mut ev);
    holes
        .iter()
        .map(|&len_s| {
            let cuts = e.sound_hole(len_s);
            ev.clear();
            e.push_audio(blocks.next().unwrap(), &mut ev);
            let cut = |x: &&EngineEvent| matches!(x, EngineEvent::WordCut { .. });
            (cuts, ev.iter().filter(cut).count())
        })
        .collect()
}

/// T44.43c: of holes of 60 ms every 3.3 s only the first three cut; every 10 s all of them do, and so does a long one after three short ones.
#[test]
fn holes_that_come_very_often_cut_nothing() {
    // (short words one after another: nearly every hole falls in one, and each word ends before the next hole)
    let (audio, _) = clip(&["DL1ABC"; 30].join(" "));
    assert!(audio.len() as f64 / RATE > 75.0, "{}", audio.len());
    let dense = cuts_after(&audio, 3.3, &[0.06; 7]);
    assert!(dense[..3].iter().all(|h| h.0), "{dense:?}");
    assert!(dense[..3].iter().any(|h| h.1 > 0), "{dense:?}");
    assert!(dense[3..].iter().all(|h| !h.0), "{dense:?}");
    // (the marks right after the fourth belong to the word that the third one cut)
    assert!(dense[4..].iter().all(|h| h.1 == 0), "{dense:?}");

    let rare = cuts_after(&audio, 10.0, &[0.06; 6]);
    assert!(rare.iter().all(|h| h.0), "{rare:?}");
    assert!(rare.iter().filter(|h| h.1 > 0).count() >= 3, "{rare:?}");

    let long = cuts_after(&audio, 3.3, &[0.06, 0.06, 0.06, 3.0, 0.06]);
    assert!(long.iter().all(|h| h.0), "{long:?}");
}
