#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Engine integration tests (T3.3), signals from cw_sim::render.

use cw_core::decoder::{chars_to_string, DecodedChar};
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{QrmStation, Scenario, Station};
use cw_sim::tx::TxParams;
use cw_testkit::blocks;

const TEXT: &str = "VVV VVV CQ TEST SP9ABC 5NN 14";
const WANT: &str = "CQ TEST SP9ABC 5NN 14";

fn station(text: &str, wpm: f64, freq: f64) -> Station {
    Station {
        text: text.into(),
        fist: Fist::machine(wpm),
        tx: TxParams::clean(freq),
        fading: Fading::None,
    }
}

fn scenario(text: &str, wpm: f64, freq: f64, snr: f64) -> Scenario {
    Scenario {
        seed: 1,
        lead_in_s: 1.0,
        lead_out_s: 1.5,
        min_content_s: 0.0,
        primary: station(text, wpm, freq),
        callsigns: vec![],
        snr_db: snr,
        qrm: vec![],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    }
}

fn cfg(rate: u32, mode: Mode) -> EngineConfig {
    EngineConfig {
        rtty: None,
        sample_rate: rate,
        mode,
        decoder: DecoderKind::Classic,
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
    }
}

fn run(cfg: EngineConfig, audio: &[f32], split: &[&[f32]]) -> Vec<EngineEvent> {
    let mut e = Engine::new(cfg).unwrap();
    let mut ev = Vec::new();
    if split.is_empty() {
        e.push_audio(audio, &mut ev);
    } else {
        for b in split {
            e.push_audio(b, &mut ev);
        }
    }
    e.finish(&mut ev);
    ev
}

fn chars_of(ev: &[EngineEvent], channel: u32) -> Vec<DecodedChar> {
    ev.iter()
        .filter_map(|e| match e {
            EngineEvent::Char { channel: c, ch } if *c == channel => Some(ch.clone()),
            _ => None,
        })
        .collect()
}

fn text_of(ev: &[EngineEvent], channel: u32) -> String {
    chars_to_string(&chars_of(ev, channel))
}

fn count(ev: &[EngineEvent], f: impl Fn(&EngineEvent) -> bool) -> usize {
    ev.iter().filter(|e| f(e)).count()
}

#[test]
fn fixed_decodes_and_opens_once() {
    let (audio, _) = render(&scenario(TEXT, 20.0, 600.0, 20.0));
    let ev = run(cfg(8000, Mode::Fixed { freq_hz: 600.0 }), &audio, &[]);
    let opened: Vec<_> = ev
        .iter()
        .filter_map(|e| match e {
            EngineEvent::ChannelOpened {
                channel, time_s, ..
            } => Some((*channel, *time_s)),
            _ => None,
        })
        .collect();
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].0, 0);
    assert!(opened[0].1.abs() < 1e-12);
    assert!(text_of(&ev, 0).contains(WANT), "{:?}", text_of(&ev, 0));
}

#[test]
fn fixed_is_block_independent() {
    let (audio, _) = render(&scenario(TEXT, 20.0, 600.0, 10.0));
    let whole = run(cfg(8000, Mode::Fixed { freq_hz: 600.0 }), &audio, &[]);
    let split = run(
        cfg(8000, Mode::Fixed { freq_hz: 600.0 }),
        &audio,
        &blocks(&audio),
    );
    assert_eq!(chars_of(&whole, 0), chars_of(&split, 0));
    assert!(!chars_of(&whole, 0).is_empty());
}

#[test]
fn input_48k_matches_8k() {
    let (a8, _) = render(&scenario(TEXT, 20.0, 600.0, 20.0));
    let mut a48 = Vec::with_capacity(a8.len() * 6);
    for w in a8.windows(2) {
        for k in 0..6 {
            a48.push(w[0] + (w[1] - w[0]) * k as f32 / 6.0);
        }
    }
    a48.extend(std::iter::repeat_n(*a8.last().unwrap(), 6));
    let e8 = run(cfg(8000, Mode::Fixed { freq_hz: 600.0 }), &a8, &[]);
    let e48 = run(cfg(48000, Mode::Fixed { freq_hz: 600.0 }), &a48, &[]);
    assert!(text_of(&e48, 0).contains(WANT), "{:?}", text_of(&e48, 0));
    let (c8, c48) = (chars_of(&e8, 0), chars_of(&e48, 0));
    let mut compared = 0;
    for (a, b) in c8.iter().zip(&c48) {
        if a.token == b.token {
            assert!(
                (a.time_s - b.time_s).abs() < 0.05,
                "{} vs {}",
                a.time_s,
                b.time_s
            );
            compared += 1;
        }
    }
    assert!(compared >= 25, "{compared}");
}

fn long_text(base: &str, reps: usize) -> String {
    vec![base; reps].join(" ")
}

#[test]
fn single_follows_signal_at_650() {
    let text = long_text(TEXT, 3);
    let (audio, labels) = render(&scenario(&text, 25.0, 650.0, 15.0));
    assert!(labels.duration_s > 20.0, "{}", labels.duration_s);
    let mode = Mode::Single {
        target_hz: 600.0,
        capture_hz: 100.0,
    };
    let mut e = Engine::new(cfg(8000, mode)).unwrap();
    let mut ev = Vec::new();
    let mut opened_near_650_at = None;
    for b in audio.chunks(1024) {
        e.push_audio(b, &mut ev);
        if opened_near_650_at.is_none() {
            if let Some(c) = e.channels().first() {
                if (c.freq_hz - 650.0).abs() <= 5.0 {
                    opened_near_650_at = Some(e.stream_time_s());
                }
            }
        }
    }
    e.finish(&mut ev);
    let t = opened_near_650_at.expect("never tuned to 650 Hz");
    assert!(t <= 6.0, "tuned only at {t}");
    let last = ev
        .iter()
        .filter_map(|x| match x {
            EngineEvent::ChannelOpened { channel, .. } => Some(*channel),
            _ => None,
        })
        .max()
        .unwrap();
    assert!(last >= 1);
    assert!(
        text_of(&ev, last).contains(WANT),
        "{:?}",
        text_of(&ev, last)
    );
}

/// T11.5 scenario: target 640 Hz; the wanted station at 650 Hz and a `rel_db` stronger one at
/// 560 Hz (both inside the 100 Hz capture range), on the air before the wanted one keys.
/// Returns the channel frequency at the end and the text of all channels in time order.
fn nearer_vs_stronger(rel_db: f64) -> (f64, String) {
    let text = long_text(TEXT, 3);
    let mut sc = scenario(&text, 25.0, 650.0, 15.0);
    sc.qrm.push(QrmStation {
        station: station(&long_text("TEST DL1XYZ 5NN 23 DL1XYZ", 6), 20.0, 560.0),
        rel_db,
        start_s: -2.0,
    });
    let (audio, _) = render(&sc);
    let mode = Mode::Single {
        target_hz: 640.0,
        capture_hz: 100.0,
    };
    let mut e = Engine::new(cfg(8000, mode)).unwrap();
    let mut ev = Vec::new();
    let mut last_freq = 0.0;
    for b in audio.chunks(1024) {
        e.push_audio(b, &mut ev);
        if let Some(c) = e.channels().first() {
            last_freq = c.freq_hz;
        }
    }
    e.finish(&mut ev);
    // single mode may hand the signal over between channel ids: join them in time order
    let mut all: Vec<DecodedChar> = ev
        .iter()
        .filter_map(|x| match x {
            EngineEvent::Char { ch, .. } => Some(ch.clone()),
            _ => None,
        })
        .collect();
    all.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
    (last_freq, chars_to_string(&all))
}

#[test]
fn single_picks_the_nearer_weaker_station_over_a_stronger_farther_one() {
    // 10 dB stronger: the channel stays on the nearer station and never decodes the other one
    // (the classic decoder's text is poor with +10 dB QRM 90 Hz away, so only selection is checked)
    let (freq, got) = nearer_vs_stronger(10.0);
    assert!((freq - 650.0).abs() <= 5.0, "ended at {freq} Hz");
    assert!(!got.contains("DL1XYZ"), "{got:?}");
    // 6 dB stronger: the nearer station's text is decoded
    let (freq, got) = nearer_vs_stronger(6.0);
    assert!((freq - 650.0).abs() <= 5.0, "ended at {freq} Hz");
    assert!(got.contains(WANT), "{got:?}");
    assert!(!got.contains("DL1XYZ"), "{got:?}");
}

fn two_station_scenario() -> (Scenario, &'static str, &'static str) {
    let a = "CQ CQ DE SP9ABC SP9ABC K";
    let b = "TEST DL1XYZ 5NN 23 DL1XYZ";
    let mut sc = scenario(&long_text(a, 5), 22.0, 600.0, 20.0);
    sc.qrm.push(QrmStation {
        station: station(&long_text(b, 4), 18.0, 900.0),
        rel_db: 0.0,
        start_s: 0.5,
    });
    (sc, "CQ DE SP9ABC", "DL1XYZ 5NN 23")
}

#[test]
fn multi_two_stations() {
    let (sc, ta, tb) = two_station_scenario();
    let (audio, labels) = render(&sc);
    assert!(labels.duration_s > 20.0);
    let ev = run(cfg(8000, Mode::Multi { max_channels: 4 }), &audio, &[]);
    let opened: Vec<(u32, f64)> = ev
        .iter()
        .filter_map(|e| match e {
            EngineEvent::ChannelOpened {
                channel, freq_hz, ..
            } => Some((*channel, *freq_hz)),
            _ => None,
        })
        .collect();
    let at = |f: f64| opened.iter().find(|o| (o.1 - f).abs() < 10.0).map(|o| o.0);
    let (ca, cb) = (at(600.0).expect("600 Hz"), at(900.0).expect("900 Hz"));
    let (xa, xb) = (text_of(&ev, ca), text_of(&ev, cb));
    assert_eq!(opened.len(), 2, "{opened:?}");
    assert!(xa.contains(ta), "{xa:?}");
    assert!(xb.contains(tb), "{xb:?}");
    assert!(
        xb.contains("DL1XYZ 5NN 23 DL1XYZ"),
        "end of station B missing: {xb:?}"
    );
    assert!(
        xa.trim_end().ends_with("SP9ABC SP9ABC K"),
        "end of station A: {xa:?}"
    );
    assert!(
        !xa.contains("DL1XYZ") && !xb.contains("SP9ABC"),
        "crosstalk: {xa:?} / {xb:?}"
    );
}

/// Weak station B at 1000 Hz, strong station A 40 Hz above it (T29.2): the frequencies of the two
/// channels (B's, A's) at every block in which both are open.
fn weak_next_to_strong() -> Vec<(f64, f64)> {
    let a = "CQ CQ DE SP9ABC SP9ABC K";
    let b = "TEST DL1XYZ 5NN 23 DL1XYZ";
    let mut sc = scenario(&long_text(a, 6), 22.0, 1040.0, 25.0);
    sc.qrm.push(QrmStation {
        station: station(&long_text(b, 5), 18.0, 1000.0),
        rel_db: -6.0,
        start_s: 0.5,
    });
    let (audio, _) = render(&sc);
    let mut e = Engine::new(cfg(8000, Mode::Multi { max_channels: 4 })).unwrap();
    let (mut ev, mut pairs) = (Vec::new(), Vec::new());
    for blk in audio.chunks(800) {
        e.push_audio(blk, &mut ev);
        let mut ch = e.channels();
        ch.sort_by(|x, y| x.freq_hz.total_cmp(&y.freq_hz));
        if let [lo, hi] = ch.as_slice() {
            pairs.push((lo.freq_hz, hi.freq_hz));
        }
    }
    pairs
}

#[test]
fn multi_keeps_a_weak_channel_off_the_strong_neighbour() {
    let pairs = weak_next_to_strong();
    assert!(pairs.len() > 100, "{}", pairs.len());
    // B's channel may move towards A by 0.4 * 40 Hz = 16 Hz from its own track (the track's own
    // frequency estimate adds a few Hz), and the two channels never come within 12 Hz of each
    // other; without the limit AFC captures B's channel onto A's signal (distance 0)
    let top = pairs.iter().map(|p| p.0).fold(f64::MIN, f64::max);
    let closest = pairs.iter().map(|p| p.1 - p.0).fold(f64::MAX, f64::min);
    assert!(top < 1000.0 + 16.0 + 4.0, "weak channel reached {top} Hz");
    assert!(closest > 12.0, "channels came within {closest} Hz");
}

#[test]
fn a_channel_of_multi_stays_on_tune_and_the_others_keep_their_capture_step() {
    // T67.66: weak stations that keep their tone. The channels open at the tone of a track, within 1 Hz of the station; the capture step, which
    // went on until a noisy window said more than 1 Hz, took them up to several Hz away
    let farthest = |mode: &Mode, capture: Option<bool>| {
        let far = |seed: u64| {
            let mut sc = scenario(&long_text("CQ TEST SP9ABC K", 8), 24.0, 700.0, -5.0);
            sc.seed = seed;
            let (audio, _) = render(&sc);
            let mut e = Engine::new(cfg(8000, mode.clone())).unwrap();
            if let Some(on) = capture {
                e.set_afc_capture(on);
            }
            let (mut ev, mut far) = (Vec::new(), 0.0f64);
            for b in audio.chunks(1024) {
                e.push_audio(b, &mut ev);
                let own = e.channels();
                let own = own.iter().filter(|c| (c.freq_hz - 700.0).abs() < 60.0);
                far = own.fold(far, |far, c| far.max((c.freq_hz - 700.0).abs()));
            }
            assert!(!chars_of(&ev, 0).is_empty(), "seed {seed}: nothing read");
            far
        };
        (1..=6).map(far).fold(0.0, f64::max)
    };
    let multi = Mode::Multi { max_channels: 4 };
    let now = farthest(&multi, None);
    assert!(now < 1.5, "{now}");
    let single = Mode::Single {
        target_hz: 700.0,
        capture_hz: 100.0,
    };
    assert_eq!(farthest(&single, None), farthest(&single, Some(true)));
    let fixed = Mode::Fixed { freq_hz: 700.0 };
    assert_eq!(farthest(&fixed, None), farthest(&fixed, Some(false)));
}

#[test]
fn a_channel_of_multi_stays_at_its_track_beside_a_neighbour_that_sends_as_well() {
    // T67.66: 50 Hz apart, the other one 3 dB weaker. The AFC took the two channels 10 and 15 Hz towards each other, and the text was lost
    let text = long_text("CQ CQ DE SP9ABC SP9ABC TEST K", 5);
    let mut sc = scenario(&text, 22.0, 600.0, 25.0);
    sc.qrm.push(QrmStation {
        station: station(&text, 22.0, 650.0),
        rel_db: -3.0,
        start_s: 0.1,
    });
    let (audio, _) = render(&sc);
    let mut e = Engine::new(cfg(8000, Mode::Multi { max_channels: 4 })).unwrap();
    let mut ev = Vec::new();
    for b in audio.chunks(1024) {
        e.push_audio(b, &mut ev);
        for (c, hz) in e.channels().iter().zip([600.0, 650.0]) {
            assert!((c.freq_hz - hz).abs() < 4.0, "{hz}: {}", c.freq_hz);
        }
    }
    assert_eq!(e.channels().len(), 2);
    e.finish(&mut ev);
    let read = chars_to_string(&chars_of(&ev, 0));
    assert!(read.matches("SP9ABC SP9ABC TEST K").count() >= 4, "{read}");
}

#[test]
fn multi_afc_bounds_do_not_touch_fixed_and_single() {
    // a lone station 20 Hz off the fixed tuning is still captured by AFC in Fixed and Single
    // (no bounds there): the channel ends within a few Hz of the station
    let sc = scenario(&long_text("CQ TEST SP9ABC K", 8), 22.0, 620.0, 20.0);
    let (audio, _) = render(&sc);
    let single = Mode::Single {
        target_hz: 600.0,
        capture_hz: 100.0,
    };
    for mode in [Mode::Fixed { freq_hz: 600.0 }, single] {
        let mut e = Engine::new(cfg(8000, mode.clone())).unwrap();
        let mut ev = Vec::new();
        e.push_audio(&audio, &mut ev);
        let f = e.channels().first().map(|c| c.freq_hz).unwrap_or(0.0);
        assert!((f - 620.0).abs() < 5.0, "{mode:?}: {f}");
    }
}

#[test]
fn the_afc_range_holds_a_fixed_channel_near_its_frequency_and_touches_nothing_else() {
    // a station 20 Hz off: without the range the channel goes to it, with 8 Hz it stops there, also after a new opening
    let sc = scenario(&long_text("CQ TEST SP9ABC K", 8), 22.0, 620.0, 20.0);
    let (audio, _) = render(&sc);
    let single = Mode::Single {
        target_hz: 600.0,
        capture_hz: 100.0,
    };
    let ran = |mode: &Mode, range: Option<Option<f64>>| {
        let mut e = Engine::new(cfg(8000, mode.clone())).unwrap();
        e.set_afc_capture(true);
        if let Some(r) = range {
            e.set_afc_range(r);
        }
        let mut ev = Vec::new();
        e.push_audio(&audio, &mut ev);
        let f = e.channels().first().map(|c| c.freq_hz).unwrap_or(0.0);
        e.finish(&mut ev);
        let chars: Vec<_> = chars_of(&ev, 0)
            .iter()
            .map(|c| (c.token, c.time_s))
            .collect();
        (f, chars)
    };
    let fixed = Mode::Fixed { freq_hz: 600.0 };
    let free = ran(&fixed, None);
    assert!((free.0 - 620.0).abs() < 5.0, "{}", free.0);
    assert!(ran(&fixed, Some(None)) == free, "no range = no change");
    let held = ran(&fixed, Some(Some(8.0))).0;
    assert!((held - 608.0).abs() < 1e-6, "{held}");
    assert!(
        ran(&single, Some(Some(8.0))) == ran(&single, None),
        "Single has no range"
    );
    let mut e = Engine::new(cfg(8000, fixed)).unwrap();
    e.set_afc_range(Some(8.0));
    let mut ev = Vec::new();
    e.set_mode(Mode::Fixed { freq_hz: 605.0 }, &mut ev);
    e.push_audio(&audio, &mut ev);
    let f = e.channels().first().map(|c| c.freq_hz).unwrap_or(0.0);
    assert!((f - 613.0).abs() < 1e-6, "{f}");
    // the station went on: the channel comes to the edge of the moved range at once, and the AFC keeps within it
    e.move_afc_range(630.0);
    let f = e.channels().first().map(|c| c.freq_hz).unwrap_or(0.0);
    assert!((f - 622.0).abs() < 1e-6, "{f}");
    e.push_audio(&audio, &mut ev);
    let f = e.channels().first().map(|c| c.freq_hz).unwrap_or(0.0);
    assert!((f - 622.0).abs() < 1e-6, "{f}");
    // without a range nothing moves
    e.set_afc_range(None);
    e.move_afc_range(700.0);
    let g = e.channels().first().map(|c| c.freq_hz).unwrap_or(0.0);
    assert!((g - f).abs() < 1e-9, "{g}");
}

#[test]
fn afc_can_be_switched_while_running_and_unchanged_means_identical_decoding() {
    let sc = scenario(&long_text("CQ TEST SP9ABC K", 8), 22.0, 620.0, 20.0);
    let (audio, _) = render(&sc);
    let mode = Mode::Fixed { freq_hz: 600.0 };
    let freq = |e: &Engine| e.channels().first().map(|c| c.freq_hz).unwrap_or(0.0);
    // AFC off from the start: the channel stays at 600 Hz; switched on in the middle: it follows the station
    let mut off = cfg(8000, mode.clone());
    off.afc = false;
    let mut e = Engine::new(off).unwrap();
    assert!(!e.afc());
    let mut ev = Vec::new();
    let half = audio.len() / 2;
    e.push_audio(&audio[..half], &mut ev);
    assert!((freq(&e) - 600.0).abs() < 1e-9, "{}", freq(&e));
    e.set_afc(true);
    assert!(e.afc());
    e.push_audio(&audio[half..], &mut ev);
    assert!((freq(&e) - 620.0).abs() < 5.0, "{}", freq(&e));
    // switched off again: it stays where it is
    let at = freq(&e);
    e.set_afc(false);
    e.push_audio(&audio, &mut ev);
    assert!((freq(&e) - at).abs() < 1e-9, "{} {}", freq(&e), at);
    // a channel opened later takes the setting too: Fixed reopens on a new mode
    e.set_mode(Mode::Fixed { freq_hz: 600.0 }, &mut ev);
    e.push_audio(&audio, &mut ev);
    assert!((freq(&e) - 600.0).abs() < 1e-9, "off: {}", freq(&e));
    // the same value as the engine already has changes nothing: the same events, bit for bit
    let plain = run(cfg(8000, mode.clone()), &audio, &[]);
    let mut e = Engine::new(cfg(8000, mode)).unwrap();
    let mut same = Vec::new();
    e.set_afc(true);
    e.push_audio(&audio[..half], &mut same);
    e.set_afc(true);
    e.push_audio(&audio[half..], &mut same);
    e.finish(&mut same);
    assert_eq!(text_of(&plain, 0), text_of(&same, 0));
    let times = |ev: &[EngineEvent]| {
        chars_of(ev, 0)
            .iter()
            .map(|c| (c.token, c.time_s))
            .collect::<Vec<_>>()
    };
    assert_eq!(times(&plain), times(&same));
}

#[test]
fn multi_max_one_channel_at_a_time() {
    let (sc, _, _) = two_station_scenario();
    let (audio, _) = render(&sc);
    let ev = run(cfg(8000, Mode::Multi { max_channels: 1 }), &audio, &[]);
    let mut open = 0i32;
    let mut peak = 0;
    let mut opened = 0;
    for e in &ev {
        match e {
            EngineEvent::ChannelOpened { .. } => {
                open += 1;
                opened += 1;
                peak = peak.max(open);
            }
            EngineEvent::ChannelClosed { .. } => open -= 1,
            _ => {}
        }
    }
    assert!(opened >= 1);
    assert_eq!(peak, 1);
    assert_eq!(open, 0);
}

#[test]
fn finish_closes_every_open_channel() {
    let (sc, _, _) = two_station_scenario();
    let (audio, _) = render(&sc);
    let mut e = Engine::new(cfg(8000, Mode::Multi { max_channels: 4 })).unwrap();
    let mut ev = Vec::new();
    e.push_audio(&audio, &mut ev);
    let open_ids: Vec<u32> = e.channels().iter().map(|c| c.channel).collect();
    assert_eq!(open_ids.len(), 2);
    let mut fin = Vec::new();
    e.finish(&mut fin);
    for id in open_ids {
        assert_eq!(
            count(
                &fin,
                |x| matches!(x, EngineEvent::ChannelClosed { channel, .. } if *channel == id)
            ),
            1
        );
    }
    assert!(e.channels().is_empty());
}

#[test]
fn spectrum_event_count_matches_rows() {
    let (audio, _) = render(&scenario("CQ", 20.0, 600.0, 10.0));
    let mut c = cfg(8000, Mode::Fixed { freq_hz: 600.0 });
    c.emit_spectrum = true;
    let ev = run(c, &audio, &blocks(&audio));
    let rows = (audio.len() - 1024) / 256 + 1;
    assert_eq!(
        count(&ev, |e| matches!(e, EngineEvent::Spectrum { .. })),
        rows
    );
    assert!(ev
        .iter()
        .any(|e| matches!(e, EngineEvent::Spectrum { power, .. } if power.len() == 513)));
}

#[test]
fn set_mode_reopens_with_larger_ids() {
    let (audio, _) = render(&scenario("CQ TEST", 20.0, 600.0, 20.0));
    let mut e = Engine::new(cfg(8000, Mode::Fixed { freq_hz: 600.0 })).unwrap();
    let mut ev = Vec::new();
    e.push_audio(&audio[..16000], &mut ev);
    assert_eq!(e.channels().len(), 1);
    let first = e.channels()[0].channel;
    let mut ev2 = Vec::new();
    e.set_mode(Mode::Fixed { freq_hz: 700.0 }, &mut ev2);
    let closed_at = ev2
        .iter()
        .position(|x| matches!(x, EngineEvent::ChannelClosed { channel, .. } if *channel == first))
        .expect("old channel closed");
    let opened_at = ev2
        .iter()
        .position(|x| matches!(x, EngineEvent::ChannelOpened { channel, .. } if *channel > first))
        .expect("new channel opened");
    assert!(opened_at > closed_at);
    let second = e.channels()[0].channel;
    assert!(second > first);
    assert!((e.channels()[0].freq_hz - 700.0).abs() < 1e-9);
    assert!(e.stream_time_s() > 1.9);
}

#[test]
fn unsupported_rate_is_error() {
    assert!(Engine::new(cfg(12345, Mode::Fixed { freq_hz: 600.0 })).is_err());
}

fn tiny_model() -> std::path::PathBuf {
    std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../testdata/model-tiny"
    ))
}

fn neural_cfg(mode: Mode) -> EngineConfig {
    EngineConfig {
        rtty: None,
        decoder: DecoderKind::Neural {
            model_dir: tiny_model(),
        },
        ..cfg(8000, mode)
    }
}

#[test]
fn neural_engine_runs_and_opens_channels() {
    let (audio, _) = render(&scenario(TEXT, 20.0, 600.0, 20.0));
    let ev = run(neural_cfg(Mode::Fixed { freq_hz: 600.0 }), &audio, &[]);
    let opened = count(&ev, |e| matches!(e, EngineEvent::ChannelOpened { .. }));
    let closed = count(&ev, |e| matches!(e, EngineEvent::ChannelClosed { .. }));
    assert_eq!(opened, 1);
    assert_eq!(closed, 1);
}

#[test]
fn neural_engine_is_block_independent() {
    let (audio, _) = render(&scenario(TEXT, 20.0, 600.0, 10.0));
    let mode = Mode::Fixed { freq_hz: 600.0 };
    let whole = run(neural_cfg(mode.clone()), &audio, &[]);
    let split = run(neural_cfg(mode), &audio, &blocks(&audio));
    assert!(!chars_of(&whole, 0).is_empty());
    assert_eq!(chars_of(&whole, 0), chars_of(&split, 0));
}

#[test]
fn neural_engine_reports_speed_from_classic_meter() {
    let (audio, _) = render(&scenario(TEXT, 20.0, 600.0, 20.0));
    let mut e = Engine::new(neural_cfg(Mode::Fixed { freq_hz: 600.0 })).unwrap();
    let mut ev = Vec::new();
    e.push_audio(&audio, &mut ev);
    let wpm = e.channels()[0].wpm.expect("speed from classic meter");
    assert!((wpm - 20.0).abs() < 4.0, "wpm {wpm}");
}

/// T67.33f: the speed for the screens comes from the letters of the network and their key-downs, so a weak signal does not raise it; the
/// decoder's own value, which the rules of decoding use, stays the one of the classic meter.
#[test]
fn a_weak_signal_does_not_raise_the_shown_speed() {
    let text = "CQ CQ DE SP9ABC SP9ABC PSE K R UR RST 599 NAME ADAM QTH KRAKOW";
    let (audio, _) = render(&scenario(text, 28.0, 600.0, -8.0));
    let mut e = Engine::new(EngineConfig {
        decoder: DecoderKind::Neural {
            model_dir: concat!(env!("CARGO_MANIFEST_DIR"), "/../../models/cw-v1-s-v7").into(),
        },
        ..neural_cfg(Mode::Fixed { freq_hz: 600.0 })
    })
    .unwrap();
    let (mut ev, mut shown, mut own) = (Vec::new(), Vec::new(), 0.0f32);
    for b in audio.chunks(2000) {
        e.push_audio(b, &mut ev);
        shown.extend(e.channels_shown()[0].wpm);
        own = own.max(e.channels()[0].wpm.unwrap());
    }
    assert!(shown.len() > 20, "shown {} times", shown.len());
    assert!(
        shown.iter().all(|w| (w / 28.0 - 1.0).abs() < 0.1),
        "{shown:?}"
    );
    assert!(own > 28.0 * 1.2, "the classic meter: {own}");
}

/// PL-2: the starting value of the speed estimate (20 WPM) is not reported as a speed while nothing was decoded: a signal outside
/// the window of a fixed channel leaves the readout empty, a signal in it gives the speed after a few characters.
#[test]
fn the_speed_is_reported_only_after_a_few_characters() {
    let (audio, _) = render(&scenario(TEXT, 12.0, 600.0, 20.0));
    let mut off = Engine::new(cfg(8000, Mode::Fixed { freq_hz: 900.0 })).unwrap();
    let mut ev = Vec::new();
    off.push_audio(&audio, &mut ev);
    assert_eq!(off.channels().len(), 1);
    assert_eq!(
        off.channels_shown()[0].wpm,
        None,
        "nothing measured, no speed"
    );
    // `channels()` is the decoder's own value as before PL-2 (annotation, bench and the wide-band tools read it)
    assert!(off.channels()[0].wpm.is_some());
    let mut on = Engine::new(cfg(8000, Mode::Fixed { freq_hz: 600.0 })).unwrap();
    let mut ev = Vec::new();
    on.push_audio(&audio, &mut ev);
    let wpm = on.channels_shown()[0].wpm.expect("measured");
    assert!((wpm - 12.0).abs() < 4.0, "wpm {wpm}");
    assert_eq!(on.channels()[0].wpm, on.channels_shown()[0].wpm);
    // before the first characters of the right signal there is no speed either
    let mut early = Engine::new(cfg(8000, Mode::Fixed { freq_hz: 600.0 })).unwrap();
    let mut ev = Vec::new();
    early.push_audio(&audio[..4000], &mut ev);
    assert_eq!(early.channels_shown()[0].wpm, None);
}

/// T21.22: with a rule that no confidence can reach, every prosign is gone and the other
/// characters are the ones the engine gives without the rule; the default is off.
#[test]
fn prosign_rule_removes_prosigns_only_and_is_off_by_default() {
    use cw_core::decoder::{ProsignFallback, ProsignRule};
    let (audio, _) = render(&scenario(TEXT, 20.0, 600.0, 20.0));
    let mode = Mode::Fixed { freq_hz: 600.0 };
    let go = |rule: Option<ProsignRule>| {
        let mut e = Engine::new(neural_cfg(mode.clone())).unwrap();
        assert!(e.prosign_rule().is_none(), "off by default");
        e.set_prosign_rule(rule);
        let mut ev = Vec::new();
        e.push_audio(&audio, &mut ev);
        e.finish(&mut ev);
        chars_of(&ev, 0)
    };
    let off = go(None);
    assert!(!off.is_empty());
    let rule = ProsignRule {
        min_conf: 2.0,
        fallback: ProsignFallback::Drop,
    };
    let on = go(Some(rule));
    let kept: Vec<_> = off
        .iter()
        .filter(|c| !cw_core::token::is_prosign(c.token))
        .cloned()
        .collect();
    assert!(on.iter().all(|c| !cw_core::token::is_prosign(c.token)));
    assert_eq!(on.len(), kept.len());
    for (a, b) in on.iter().zip(&kept) {
        assert_eq!(a.token, b.token);
    }
    // a rule that every confidence reaches changes nothing
    let lax = ProsignRule {
        min_conf: 0.0,
        fallback: ProsignFallback::Drop,
    };
    assert_eq!(go(Some(lax)), off);
}

/// T26.3: two stations that send the same text are a pair for the copy guard: with it
/// one of the two channels stops emitting (and is marked), the other keeps its text unchanged;
/// without it (the default) nothing is touched.
#[test]
fn copy_guard_silences_one_channel_of_a_pair_with_equal_text_and_is_off_by_default() {
    use cw_engine::CopyGuardConfig;
    let text = long_text("CQ CQ DE SP9ABC SP9ABC TEST K", 5);
    let mut sc = scenario(&text, 22.0, 600.0, 25.0);
    sc.qrm.push(QrmStation {
        // 80 Hz apart, where the classic decoder reads both. The pair was 40 Hz apart until T67.66; there it writes mostly `?` in both channels, before
        // that change as well as after it, and whether two texts of more than 40 characters came out was chance
        station: station(&text, 22.0, 680.0),
        rel_db: -3.0,
        start_s: 0.1,
    });
    let (audio, _) = render(&sc);
    let go = |guard: Option<CopyGuardConfig>| {
        let mut e = Engine::new(cfg(8000, Mode::Multi { max_channels: 4 })).unwrap();
        assert!(e.copy_guard().is_none(), "off by default");
        e.set_copy_guard(guard);
        let mut ev = Vec::new();
        for blk in audio.chunks(1024) {
            e.push_audio(blk, &mut ev);
        }
        e.finish(&mut ev);
        let mut ids: Vec<u32> = ev
            .iter()
            .filter_map(|x| match x {
                EngineEvent::ChannelOpened { channel, .. } => Some(*channel),
                _ => None,
            })
            .collect();
        ids.sort_unstable();
        let texts: Vec<String> = ids
            .iter()
            .map(|id| chars_to_string(&chars_of(&ev, *id)))
            .collect();
        (texts, e.copy_guard_muted().to_vec())
    };
    let (off, off_log) = go(None);
    assert!(off_log.is_empty());
    assert!(off.len() >= 2, "{off:?}");
    let long: Vec<&String> = off.iter().filter(|t| t.len() > 40).collect();
    assert!(long.len() >= 2, "both stations are read: {off:?}");
    let guard = CopyGuardConfig {
        window_chars: 8,
        min_sim: 0.7,
        conf_chars: 0,
    };
    let (on, log) = go(Some(guard));
    assert_eq!(on.len(), off.len());
    assert_eq!(log.len(), 1, "{log:?}");
    let m = log[0];
    // the silenced channel stopped, every other channel is as without the guard
    for (i, (a, b)) in on.iter().zip(&off).enumerate() {
        if i == m.channel as usize {
            assert!(a.len() < b.len(), "{a:?} vs {b:?}");
            assert!(b.starts_with(a.trim_end()), "{a:?} vs {b:?}");
        } else {
            assert_eq!(a, b);
        }
    }
    assert_ne!(m.channel, m.partner);
    assert!(m.sim >= 0.7 && m.conf <= m.partner_conf, "{m:?}");
}

/// T31.2: a telegraph-like interferer gets a channel that writes text; the interference guard
/// silences it after the horizon (characters before stay, the log marks it), a station with
/// keying (`control` cell) is not touched, and without the guard (the default) nothing changes.
#[test]
fn qrn_guard_silences_a_telegraph_channel_and_leaves_a_station_alone() {
    use cw_engine::{QrnCond, QrnFeature, QrnGuardConfig};
    use cw_sim::qrn::{qrn_cells, qrn_clip};
    let guard = QrnGuardConfig {
        horizon_s: 10.0,
        first: QrnCond {
            feature: QrnFeature::Duty,
            threshold: 0.3,
        },
        second: None,
        all: true,
    };
    let go = |cell: &str, g: Option<QrnGuardConfig>| {
        let cells = qrn_cells();
        let cell = cells.iter().find(|c| c.name == cell).unwrap();
        let (_, audio, _) = qrn_clip(cell, 0);
        let mut e = Engine::new(cfg(8000, Mode::Multi { max_channels: 8 })).unwrap();
        assert!(e.qrn_guard().is_none(), "off by default");
        e.set_qrn_guard(g);
        assert_eq!(e.qrn_guard().is_some(), g.is_some());
        let mut ev = Vec::new();
        for blk in audio.chunks(1024) {
            e.push_audio(blk, &mut ev);
        }
        e.finish(&mut ev);
        let mut ids: Vec<u32> = ev
            .iter()
            .filter_map(|x| match x {
                EngineEvent::ChannelOpened { channel, .. } => Some(*channel),
                _ => None,
            })
            .collect();
        ids.sort_unstable();
        let texts: Vec<String> = ids
            .iter()
            .map(|id| chars_to_string(&chars_of(&ev, *id)))
            .collect();
        (
            texts,
            e.qrn_guard_muted().to_vec(),
            ev,
            e.qrn_guard_decisions().to_vec(),
        )
    };
    let (off, off_log, _, off_dec) = go("tg-d10-l+20", None);
    assert!(off_log.is_empty() && off_dec.is_empty());
    let (on, log, ev, dec) = go("tg-d10-l+20", Some(guard));
    // every silenced channel has a fired decision; decisions also exist for channels left alone
    assert_eq!(dec.iter().filter(|d| d.fired).count(), log.len());
    assert!(dec.len() >= log.len() && dec.iter().all(|d| d.values[2].is_some()));
    assert_eq!(on.len(), off.len(), "the channels are the same");
    assert!(!log.is_empty(), "{off:?}");
    for m in &log {
        assert!(
            m.time_s >= 10.0 && m.values[0].is_some_and(|d| d < 0.3),
            "{m:?}"
        );
        let i = m.channel as usize;
        // text before the decision stays, text after it is gone
        assert!(on[i].len() <= off[i].len() && off[i].starts_with(on[i].trim_end()));
        assert!(chars_of(&ev, m.channel)
            .iter()
            .all(|c| c.time_s <= m.time_s + 0.1));
    }
    for (i, (a, b)) in on.iter().zip(&off).enumerate() {
        if !log.iter().any(|m| m.channel as usize == i) {
            assert_eq!(a, b);
        }
    }
    assert!(
        on.iter().map(String::len).sum::<usize>() < off.iter().map(String::len).sum::<usize>(),
        "{on:?} vs {off:?}"
    );
    // a keyed station is no interference
    let (c_off, _, _, _) = go("control-cw+5", None);
    let (c_on, c_log, _, c_dec) = go("control-cw+5", Some(guard));
    assert!(!c_dec.is_empty() && c_dec.iter().all(|d| !d.fired));
    assert!(c_log.is_empty(), "{c_log:?}");
    assert_eq!(c_on, c_off);
}

#[test]
fn missing_model_dir_is_an_error() {
    let c = EngineConfig {
        rtty: None,
        decoder: DecoderKind::Neural {
            model_dir: "does/not/exist".into(),
        },
        ..cfg(8000, Mode::Fixed { freq_hz: 600.0 })
    };
    assert!(matches!(
        Engine::new(c),
        Err(cw_engine::EngineError::Model(_))
    ));
}

/// A clean scenario through the shipped neural model (T4.9; moved to `cw-v1-s-v6` in R2, the
/// models of earlier versions are kept only in the private repository).
#[test]
fn trained_model_decodes_clean_scenario() {
    let dir = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../models/cw-v1-s-v6"
    ));
    let (audio, _) = render(&scenario(TEXT, 25.0, 600.0, 20.0));
    let ev = run(
        EngineConfig {
            rtty: None,
            decoder: DecoderKind::Neural { model_dir: dir },
            ..cfg(8000, Mode::Fixed { freq_hz: 600.0 })
        },
        &audio,
        &[],
    );
    assert!(text_of(&ev, 0).contains(WANT), "{:?}", text_of(&ev, 0));
}

#[test]
fn features_are_emitted_only_when_asked_for() {
    let (audio, _) = render(&scenario(TEXT, 20.0, 600.0, 20.0));
    let mode = || Mode::Fixed { freq_hz: 600.0 };
    let off = run(cfg(8000, mode()), &audio, &[]);
    assert_eq!(
        count(&off, |e| matches!(e, EngineEvent::Features { .. })),
        0
    );
    let on = run(
        EngineConfig {
            rtty: None,
            capture_features: true,
            context: None,
            ..cfg(8000, mode())
        },
        &audio,
        &blocks(&audio),
    );
    let frames: Vec<_> = on
        .iter()
        .filter_map(|e| match e {
            EngineEvent::Features { channel, frames } => Some((*channel, frames.len())),
            _ => None,
        })
        .collect();
    assert!(!frames.is_empty() && frames.iter().all(|(c, n)| *c == 0 && *n > 0));
    // the same characters either way: capturing does not change the decoding
    assert_eq!(chars_of(&off, 0), chars_of(&on, 0));
    // FRAMES_PER_SECOND = 250: one frame per 32 samples of 8 kHz audio, minus the few frames
    // lost to the filter latency at the start (measured: 4885 of 4900)
    let total: usize = frames.iter().map(|(_, n)| n).sum();
    let nominal = audio.len() / 32;
    assert!(
        total <= nominal && total + 32 >= nominal,
        "{total} frames for {nominal} nominal"
    );
}

fn lm_path() -> std::path::PathBuf {
    std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../models/lm-v1.json"
    ))
}

fn context_cfg(scp: Option<std::path::PathBuf>) -> cw_engine::ContextConfig {
    cw_engine::ContextConfig {
        cty_path: None,
        lm_path: lm_path(),
        scp_path: scp,
        active_path: None,
        lm_weight: 0.3,
        call_bonus: 2.0,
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
        second: None,
    }
}

#[test]
fn without_context_the_engine_behaves_as_before() {
    let (audio, _) = render(&scenario(TEXT, 20.0, 600.0, 20.0));
    let mode = || Mode::Fixed { freq_hz: 600.0 };
    let plain = run(neural_cfg(mode()), &audio, &[]);
    assert_eq!(
        count(&plain, |e| matches!(e, EngineEvent::Revision { .. })),
        0
    );
    // the classic decoder ignores a context configuration: nothing to revise, nothing breaks
    let classic = run(
        EngineConfig {
            rtty: None,
            context: Some(context_cfg(None)),
            ..cfg(8000, mode())
        },
        &audio,
        &[],
    );
    assert_eq!(
        count(&classic, |e| matches!(e, EngineEvent::Revision { .. })),
        0
    );
    assert!(text_of(&classic, 0).contains(WANT));
}

#[test]
fn context_keeps_the_raw_characters_and_reports_revisions_consistently() {
    let (audio, _) = render(&scenario(TEXT, 20.0, 600.0, 20.0));
    let mode = || Mode::Fixed { freq_hz: 600.0 };
    let scp = cw_testkit::temp_dir().join(format!("cw-engine-scp-{}.txt", std::process::id()));
    std::fs::write(&scp, "# test\nSP9ABC\nDL1XYZ\n").unwrap();
    let plain = run(neural_cfg(mode()), &audio, &[]);
    let with = run(
        EngineConfig {
            rtty: None,
            context: Some(context_cfg(Some(scp.clone()))),
            ..neural_cfg(mode())
        },
        &audio,
        &blocks(&audio),
    );
    std::fs::remove_file(&scp).ok();
    // the raw characters are exactly what they were
    assert_eq!(chars_of(&plain, 0), chars_of(&with, 0));
    for e in &with {
        if let EngineEvent::Revision {
            channel,
            t_start,
            t_end,
            raw,
            ctx,
            raw_tokens,
            ctx_tokens,
            ctx_times,
            alternatives,
            second,
            apart,
        } = e
        {
            assert_eq!(*channel, 0);
            assert!(!second && !apart, "no second opinion was asked for");
            assert!(ctx_times.is_empty(), "only a second opinion has them");
            assert!(t_end >= t_start && *t_start >= 0.0);
            assert_ne!(raw, ctx, "an event is sent only when the text differs");
            assert_ne!(raw_tokens, ctx_tokens);
            assert!(alternatives.iter().all(|a| a != ctx));
        }
    }
}

#[test]
fn kept_rows_come_out_in_stream_time_and_change_no_event() {
    let (audio, _) = render(&scenario(TEXT, 20.0, 600.0, 20.0));
    let mode = || Mode::Fixed { freq_hz: 600.0 };
    let ctx_cfg = || EngineConfig {
        rtty: None,
        context: Some(context_cfg(None)),
        ..neural_cfg(mode())
    };
    let plain = run(ctx_cfg(), &audio, &[]);
    let mut e = Engine::new(ctx_cfg()).unwrap();
    assert!(e.take_rows().is_empty(), "nothing before the switch");
    e.set_keep_rows(true);
    let mut ev = Vec::new();
    let mut rows = Vec::new();
    for b in audio.chunks(4096) {
        e.push_audio(b, &mut ev);
        rows.extend(e.take_rows());
    }
    e.finish(&mut ev);
    rows.extend(e.take_rows());
    assert!(e.take_rows().is_empty(), "handed out once");
    assert_eq!(
        chars_of(&plain, 0),
        chars_of(&ev, 0),
        "the characters do not change"
    );
    assert_eq!(
        count(&plain, |x| matches!(x, EngineEvent::Revision { .. })),
        count(&ev, |x| matches!(x, EngineEvent::Revision { .. }))
    );
    assert!(!rows.is_empty());
    let chars = chars_of(&ev, 0);
    for r in &rows {
        assert_eq!(r.channel, 0);
        assert!(r.t_start <= r.t_end && !r.rows.is_empty());
        assert_eq!(r.rows.len() % cw_core::consts::VOCAB, 0);
    }
    // every character lies within the span of some transmission's rows (the decoder stamps a
    // character shortly after its end, within the frames that follow its last row)
    for c in chars.iter().filter(|c| c.token != cw_core::token::SPACE) {
        assert!(
            rows.iter()
                .any(|r| c.time_s >= r.t_start - 0.5 && c.time_s <= r.t_end + 0.5),
            "{} at {}",
            c.token,
            c.time_s
        );
    }
    // without a context there are no rows at all
    let mut n = Engine::new(neural_cfg(mode())).unwrap();
    n.set_keep_rows(true);
    let mut ev2 = Vec::new();
    n.push_audio(&audio, &mut ev2);
    n.finish(&mut ev2);
    assert!(n.take_rows().is_empty());
}

#[test]
fn a_missing_language_model_or_book_is_an_engine_error() {
    let mode = || Mode::Fixed { freq_hz: 600.0 };
    let bad_lm = EngineConfig {
        rtty: None,
        context: Some(cw_engine::ContextConfig {
            cty_path: None,
            lm_path: "no/such/lm.json".into(),
            ..context_cfg(None)
        }),
        ..neural_cfg(mode())
    };
    assert!(matches!(
        Engine::new(bad_lm),
        Err(cw_engine::EngineError::Context(_))
    ));
    let bad_scp = EngineConfig {
        rtty: None,
        context: Some(context_cfg(Some("no/such/MASTER.SCP".into()))),
        ..neural_cfg(mode())
    };
    assert!(matches!(
        Engine::new(bad_scp),
        Err(cw_engine::EngineError::Context(_))
    ));
}

#[test]
fn every_context_profile_runs_and_never_touches_the_raw_characters() {
    use cw_engine::{ContextProfile, ExchangeFormat};
    let (audio, _) = render(&scenario(TEXT, 20.0, 600.0, 20.0));
    let mode = || Mode::Fixed { freq_hz: 600.0 };
    let plain = run(neural_cfg(mode()), &audio, &[]);
    let general = run(
        EngineConfig {
            rtty: None,
            context: Some(context_cfg(None)),
            ..neural_cfg(mode())
        },
        &audio,
        &blocks(&audio),
    );
    for profile in [
        ContextProfile::Contest {
            exchange: ExchangeFormat::RstZone,
        },
        ContextProfile::Contest {
            exchange: ExchangeFormat::RstSerial,
        },
        ContextProfile::Contest {
            exchange: ExchangeFormat::RstList(vec!["MAZ".into(), "SLK".into()]),
        },
        ContextProfile::Contest {
            exchange: ExchangeFormat::RstAny,
        },
        ContextProfile::Dx {
            dx_call: Some("3Y0J".into()),
        },
        ContextProfile::Dx { dx_call: None },
    ] {
        let ev = run(
            EngineConfig {
                rtty: None,
                context: Some(cw_engine::ContextConfig {
                    cty_path: None,
                    profile: profile.clone(),
                    ..context_cfg(None)
                }),
                ..neural_cfg(mode())
            },
            &audio,
            &blocks(&audio),
        );
        assert_eq!(chars_of(&plain, 0), chars_of(&ev, 0), "{profile:?}");
        for e in &ev {
            if let EngineEvent::Revision { raw, ctx, .. } = e {
                assert_ne!(raw, ctx, "{profile:?}");
            }
        }
    }
    // the general profile adds no scorer: the run above with it is the context of M8 itself
    assert_eq!(chars_of(&plain, 0), chars_of(&general, 0));
    // a profile that is not valid is refused when the engine is created
    for bad in [
        ContextProfile::Dx {
            dx_call: Some("not a call".into()),
        },
        ContextProfile::Contest {
            exchange: ExchangeFormat::RstList(vec![]),
        },
    ] {
        let cfg = EngineConfig {
            rtty: None,
            context: Some(cw_engine::ContextConfig {
                cty_path: None,
                profile: bad,
                ..context_cfg(None)
            }),
            ..neural_cfg(mode())
        };
        assert!(matches!(
            Engine::new(cfg),
            Err(cw_engine::EngineError::Context(_))
        ));
    }
}

/// The search settings: the ranges of `ContextConfig::validate` (0 to 3, 1 to 256, 1 to the beam),
/// with the edges in and NaN out.
#[test]
fn the_search_settings_are_checked_at_their_edges() {
    let ok = |b: f32, beam: usize, n: usize| {
        let mut c = context_cfg(None);
        c.length_bonus = b;
        c.beam = beam;
        c.n_best = n;
        c.validate().is_ok()
    };
    assert!(ok(0.0, 16, 3));
    assert!(ok(3.0, 1, 1));
    assert!(ok(3.0, 256, 256));
    assert!(!ok(3.5, 16, 3));
    assert!(!ok(-0.1, 16, 3));
    assert!(!ok(f32::NAN, 16, 3));
    assert!(!ok(0.0, 0, 1));
    assert!(!ok(0.0, 257, 3));
    assert!(!ok(0.0, 16, 0));
    assert!(!ok(0.0, 16, 17));
    assert!(!ok(0.0, 256, 257));
    assert!(cw_engine::check_search(0.0, 16, 3).is_ok());
    assert!(cw_engine::check_search(0.0, 0, 3).is_err());
}

/// A length bonus adds to the scorer of the revisions by its per-token value after the other
/// scorers; at 0 the scorer is the one of before, bit for bit.
#[test]
fn a_length_bonus_changes_the_scorer_and_zero_does_not() {
    use cw_lang::Scorer;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lm_path = root.join("models/lm-v1.json");
    let load =
        || cw_lang::NgramModel::from_json(&std::fs::read_to_string(&lm_path).unwrap()).unwrap();
    let plain = context_cfg(None);
    let base = cw_lang::NgramScorer {
        lm: load(),
        weight: plain.lm_weight,
    };
    let zero = cw_engine::scorer_from_parts(&plain, load(), None).unwrap();
    let with = cw_engine::scorer_from_parts(
        &cw_engine::ContextConfig {
            length_bonus: 1.5,
            ..plain.clone()
        },
        load(),
        None,
    )
    .unwrap();
    let prefix = cw_core::token::encode("CQ DE").unwrap();
    for next in [
        cw_core::token::encode("A").unwrap()[0],
        cw_core::token::SPACE,
    ] {
        assert_eq!(zero.extend(&prefix, next), base.extend(&prefix, next));
        let d = with.extend(&prefix, next) - base.extend(&prefix, next);
        assert!((d - 1.5).abs() < 1e-4, "{d}");
    }
}

/// The word scorer settings (T48.7): `word_bonus` 0 to 10, `word_letter_bonus` 0 to 3 (edges in, NaN
/// out), and a bonus that is not zero needs a list.
#[test]
fn the_word_settings_are_checked_at_their_edges() {
    let ok = |b: f32, l: f32, list: bool| {
        let mut c = context_cfg(None);
        c.word_bonus = b;
        c.word_letter_bonus = l;
        c.words_path = list.then(|| "databases/scowl-60.txt".into());
        c.validate().is_ok()
    };
    assert!(ok(0.0, 0.0, false));
    assert!(ok(0.0, 0.0, true));
    assert!(ok(10.0, 3.0, true));
    assert!(ok(1.0, 0.0, true));
    assert!(!ok(10.5, 0.0, true));
    assert!(!ok(-0.1, 0.0, true));
    assert!(!ok(0.0, 3.5, true));
    assert!(!ok(0.0, -0.1, true));
    assert!(!ok(f32::NAN, 0.0, true));
    assert!(!ok(0.0, f32::NAN, true));
    // a bonus without a list
    assert!(!ok(1.0, 0.0, false));
    assert!(!ok(0.0, 0.3, false));
    assert!(cw_engine::check_words(1.0, 0.3, true).is_ok());
    assert!(cw_engine::check_words(1.0, 0.3, false).is_err());
}

/// The word scorer exists only in the general profile, with a list and a bonus that is not zero.
#[test]
fn the_word_scorer_is_wanted_in_the_general_profile_with_a_list_and_a_bonus_only() {
    let mut c = context_cfg(None);
    assert!(!c.words_wanted());
    c.word_bonus = 1.0;
    assert!(!c.words_wanted(), "a bonus without a list");
    c.words_path = Some("w.txt".into());
    assert!(c.words_wanted());
    c.word_bonus = 0.0;
    assert!(!c.words_wanted(), "a list without a bonus");
    c.word_letter_bonus = 0.3;
    assert!(c.words_wanted());
    c.words_path = None;
    c.abbrev_path = Some("a.txt".into());
    assert!(c.words_wanted());
    c.profile = cw_engine::ContextProfile::Dx { dx_call: None };
    assert!(!c.words_wanted(), "never in the DX profile");
}

/// The word scorer adds `bonus + letter_bonus * length` once for a finished word of the list and
/// nothing for another word; without it (or with the contest profile) the scorer is the one of before.
#[test]
fn the_word_scorer_changes_the_scorer_only_when_it_is_asked_for() {
    use std::sync::Arc;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lm_path = root.join("models/lm-v1.json");
    let load =
        || cw_lang::NgramModel::from_json(&std::fs::read_to_string(&lm_path).unwrap()).unwrap();
    let list = Arc::new(cw_lang::WordList::from_bytes(b"NAVY\n", b"A\n"));
    let plain = context_cfg(None);
    let asked = cw_engine::ContextConfig {
        words_path: Some("words.txt".into()),
        word_bonus: 2.0,
        word_letter_bonus: 0.5,
        ..plain.clone()
    };
    let base = cw_engine::scorer_from_parts(&plain, load(), None).unwrap();
    // the list given but not asked for: the scorer of before
    let unasked =
        cw_engine::scorer_from_parts_with_words(&plain, load(), None, Some(list.clone())).unwrap();
    let with =
        cw_engine::scorer_from_parts_with_words(&asked, load(), None, Some(list.clone())).unwrap();
    // asked for, but no list in memory: the scorer of before
    let nolist = cw_engine::scorer_from_parts_with_words(&asked, load(), None, None).unwrap();
    // the contest profile: never
    let contest = cw_engine::scorer_from_parts_with_words(
        &cw_engine::ContextConfig {
            profile: cw_engine::ContextProfile::from_options("contest", Some("zone"), None)
                .unwrap(),
            ..asked.clone()
        },
        load(),
        None,
        Some(list.clone()),
    )
    .unwrap();
    let contest_base = cw_engine::scorer_from_parts(
        &cw_engine::ContextConfig {
            profile: cw_engine::ContextProfile::from_options("contest", Some("zone"), None)
                .unwrap(),
            ..plain.clone()
        },
        load(),
        None,
    )
    .unwrap();
    let enc = |s: &str| cw_core::token::encode(s).unwrap();
    let sp = cw_core::token::SPACE;
    let (navy, other) = (enc("THE NAVY"), enc("THE NAVX"));
    for (p, d) in [(&navy, 2.0 + 0.5 * 4.0), (&other, 0.0)] {
        assert_eq!(unasked.extend(p, sp), base.extend(p, sp));
        assert_eq!(nolist.extend(p, sp), base.extend(p, sp));
        assert_eq!(unasked.finish(p), base.finish(p));
        assert_eq!(contest.extend(p, sp), contest_base.extend(p, sp));
        assert_eq!(contest.finish(p), contest_base.finish(p));
        assert!((with.extend(p, sp) - base.extend(p, sp) - d).abs() < 1e-4);
        assert!((with.finish(p) - base.finish(p) - d).abs() < 1e-4);
    }
    // a character other than a space does not end the word
    let s = enc("S")[0];
    assert_eq!(with.extend(&navy, s), base.extend(&navy, s));
}

#[test]
fn the_general_profile_gives_the_revisions_of_the_context_without_profiles() {
    // T10.1: the general profile adds no scorer, so a run with it is the context of M8. The test
    // model is untrained, so the revision is a made-up reading; what counts is that it stays
    // exactly what it was before profiles existed (a snapshot taken with the commit that added
    // them, after M8 and its book, the language model and the safeguard were in place).
    let (audio, _) = render(&scenario(TEXT, 20.0, 600.0, 20.0));
    let scp = cw_testkit::temp_dir().join(format!("cw-engine-scp-g-{}.txt", std::process::id()));
    std::fs::write(&scp, "# test\nSP9ABC\nDL1XYZ\n").unwrap();
    let ev = run(
        EngineConfig {
            rtty: None,
            context: Some(context_cfg(Some(scp.clone()))),
            ..neural_cfg(Mode::Fixed { freq_hz: 600.0 })
        },
        &audio,
        &blocks(&audio),
    );
    std::fs::remove_file(&scp).ok();
    let revs: Vec<(String, String)> = ev
        .iter()
        .filter_map(|e| match e {
            EngineEvent::Revision { raw, ctx, .. } => Some((raw.clone(), ctx.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(revs.len(), 1);
    assert_eq!(
        revs[0].0,
        "O,ORORO,O,ORORO,ORO,ORORO,ORORO,ORORORORORO,O,O,O,O,O,O,O"
    );
    assert!(revs[0]
        .1
        .starts_with("TEST TU 73 ES GL TNX FER RPRT UR RPRT UR"));
    assert!(revs[0].1.ends_with("RPRT UR RPRT"));
    assert_eq!(revs[0].1.len(), REV_LEN);
}

/// Length of the revised text of the snapshot above.
const REV_LEN: usize = 469;

/// (opening time, text) of the multi channels opened near `freq`.
fn multi_near(ev: &[EngineEvent], freq: f64) -> Vec<(f64, String)> {
    ev.iter()
        .filter_map(|e| match e {
            EngineEvent::ChannelOpened {
                channel,
                freq_hz,
                time_s,
            } if (freq_hz - freq).abs() < 50.0 => Some((*time_s, text_of(ev, *channel))),
            _ => None,
        })
        .collect()
}

#[test]
fn multi_channel_starts_with_the_lookback_and_keeps_the_first_character() {
    // T14.2: a short call after 8 s of noise; without the look-back the channel opened about
    // 0.8 s late and lost the first character or two (pileup-v1 baseline)
    let mut sc = scenario("SP9ABC", 28.0, 650.0, 10.0);
    sc.lead_in_s = 8.0;
    sc.lead_out_s = 3.0;
    let (audio, labels) = render(&sc);
    let t_first = labels.chars[0].t_start;
    let ev = run(cfg(8000, Mode::Multi { max_channels: 4 }), &audio, &[]);
    let near = multi_near(&ev, 650.0);
    assert_eq!(near.len(), 1, "{near:?}");
    let (t_open, text) = &near[0];
    assert!(*t_open < t_first, "opened at {t_open}, signal at {t_first}");
    assert!(*t_open >= 0.0);
    assert_eq!(text.trim(), "SP9ABC", "{text:?}");
    // the look-back is the same for any block split
    let split = run(
        cfg(8000, Mode::Multi { max_channels: 4 }),
        &audio,
        &blocks(&audio),
    );
    assert_eq!(multi_near(&split, 650.0), near);
}

/// One call after `lead` s of noise, or (with `pause`) a second call after that pause; `fixed`,
/// model `cw-v1-s-v6`, 28 WPM. Returns whether the call that is scored (the first without a
/// pause, the second with one) was decoded as a whole word.
fn silence_probe(lead: f64, pause: Option<f64>, clip: u32) -> bool {
    use cw_core::rng::{mix, Rng};
    use cw_core::score::callsign_hits;
    use cw_sim::textgen::{gen_callsign, keyed_duration_s};
    let mut rng = Rng::from_seed(mix(mix(777_002) ^ u64::from(clip)));
    let f = rng.range(400.0, 900.0);
    let c1 = gen_callsign(&mut rng);
    let c2 = gen_callsign(&mut rng);
    let d1 = keyed_duration_s(&c1, 28.0, 3.0, 7.0);
    let mut sc = scenario(&c1, 28.0, f, 10.0);
    sc.seed = mix(u64::from(clip) ^ 0x52);
    sc.lead_in_s = lead;
    sc.lead_out_s = 3.0;
    sc.rx = RxParams {
        filter: None,
        agc: None,
        out_rms_dbfs: Some(-20.0),
    };
    if let Some(p) = pause {
        sc.qrm.push(QrmStation {
            station: station(&c2, 28.0, f),
            rel_db: 0.0,
            start_s: lead + d1 + p,
        });
        sc.min_content_s = d1 + p + keyed_duration_s(&c2, 28.0, 3.0, 7.0);
    }
    let (audio, _) = render(&sc);
    let dir = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../models/cw-v1-s-v6"
    ));
    let ev = run(
        EngineConfig {
            rtty: None,
            decoder: DecoderKind::Neural { model_dir: dir },
            ..cfg(8000, Mode::Fixed { freq_hz: f })
        },
        &audio,
        &blocks(&audio),
    );
    let want = if pause.is_some() { c2 } else { c1 };
    callsign_hits(&[want], &text_of(&ev, 0)).0 == 1
}

/// Calls decoded out of 40 clips, on four threads.
fn silence_probe_hits(lead: f64, pause: Option<f64>) -> usize {
    let hits = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for t in 0..4u32 {
            let hits = &hits;
            s.spawn(move || {
                for clip in (t..40).step_by(4) {
                    if silence_probe(lead, pause, clip) {
                        hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            });
        }
    });
    hits.into_inner()
}

/// T14.10: the GRU state reset after 3 s of silence must not fall inside a character. With the
/// old rule (blank CTC outputs only) a call starting 2.7-2.9 s after the stream start was lost in
/// most clips, and a call after an 8-13 s pause in 72-85% (T14.10; thresholds
/// fixed from a probe on other seeds before the change).
#[test]
fn neural_keeps_the_first_call_around_the_silence_reset() {
    for lead in [2.5, 2.7, 2.9, 3.1] {
        let n = silence_probe_hits(lead, None);
        assert!(n >= 36, "lead-in {lead} s: {n}/40");
    }
    for pause in [8.0, 13.0] {
        let n = silence_probe_hits(1.5, Some(pause));
        assert!(n >= 28, "pause {pause} s: {n}/40");
    }
}

fn candidates(ev: &[EngineEvent]) -> Vec<cw_engine::CallCandidate> {
    ev.iter()
        .filter_map(|e| match e {
            EngineEvent::CallCandidate(c) => Some(c.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn two_repeats_of_a_callsign_become_one_candidate_seen_twice() {
    let (audio, _) = render(&scenario("CQ SP9ABC SP9ABC", 22.0, 600.0, 20.0));
    let ev = run(cfg(8000, Mode::Fixed { freq_hz: 600.0 }), &audio, &[]);
    let c = candidates(&ev);
    let calls: Vec<&cw_engine::CallCandidate> = c.iter().filter(|c| c.text == "SP9ABC").collect();
    assert_eq!(calls.len(), 2, "{c:?}"); // one event per word, the same candidate
    assert_eq!(calls[0].id, calls[1].id);
    assert_eq!((calls[0].seen, calls[1].seen), (1, 2));
    assert!(calls[1].t_first < calls[1].t_last);
    assert!((calls[1].freq_min_hz - 600.0).abs() < 5.0, "{calls:?}");
    // the candidate comes after the characters it is made of
    let last_call = ev
        .iter()
        .rposition(|e| matches!(e, EngineEvent::CallCandidate(_)))
        .unwrap();
    assert!(
        last_call
            > ev.iter()
                .rposition(|e| matches!(e, EngineEvent::Char { .. }))
                .unwrap()
    );
}

#[test]
fn candidates_do_not_depend_on_the_block_size_and_do_not_touch_the_text() {
    let (audio, _) = render(&scenario("CQ SP9ABC SP9ABC", 22.0, 600.0, 20.0));
    let a = run(cfg(8000, Mode::Fixed { freq_hz: 600.0 }), &audio, &[]);
    let split = blocks(&audio);
    let b = run(cfg(8000, Mode::Fixed { freq_hz: 600.0 }), &audio, &split);
    assert_eq!(
        format!("{:?}", candidates(&a)),
        format!("{:?}", candidates(&b))
    );
    assert_eq!(text_of(&a, 0), text_of(&b, 0));
    assert!(
        text_of(&a, 0).contains("SP9ABC SP9ABC"),
        "{}",
        text_of(&a, 0)
    );
}

#[test]
fn a_word_open_at_the_end_is_reported_by_finish() {
    // no trailing space is decoded after the last word
    let (audio, _) = render(&scenario("CQ SP9ABC", 22.0, 600.0, 20.0));
    let ev = run(cfg(8000, Mode::Fixed { freq_hz: 600.0 }), &audio, &[]);
    assert!(candidates(&ev).iter().any(|c| c.text == "SP9ABC"));
}

/// Second callsigns decoded as words of their own, out of 40 `pause-v1` clips from `first` on
/// (`pause-13+10-fixed`: 13 s break, +10 dB), model `cw-v1-s-v6`.
fn pause_second_call_hits(first: u32) -> usize {
    use cw_core::score::callsign_hits;
    use cw_sim::pause::{pause_cells, pause_scenario};
    let cell = pause_cells()
        .into_iter()
        .find(|c| c.name == "pause-13+10-fixed")
        .unwrap();
    let hits = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for t in 0..4u32 {
            let (hits, cell) = (&hits, &cell);
            s.spawn(move || {
                for clip in (first + t..first + 40).step_by(4) {
                    let sc = pause_scenario(cell, clip);
                    let (audio, _) = render(&sc);
                    let dir = std::path::PathBuf::from(concat!(
                        env!("CARGO_MANIFEST_DIR"),
                        "/../../models/cw-v1-s-v6"
                    ));
                    let ev = run(
                        EngineConfig {
                            rtty: None,
                            decoder: DecoderKind::Neural { model_dir: dir },
                            ..cfg(
                                8000,
                                Mode::Fixed {
                                    freq_hz: sc.primary.tx.freq_hz,
                                },
                            )
                        },
                        &audio,
                        &blocks(&audio),
                    );
                    let second = sc.callsigns[1].clone();
                    if callsign_hits(&[second], &text_of(&ev, 0)).0 == 1 {
                        hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            });
        }
    });
    hits.into_inner()
}

/// T14.14: a callsign sent after a long break comes out as a word of its own, not glued to the
/// last character before the break. Without the rule this cell gives about 86% (`pause-v1`
/// baseline); the threshold was fixed from clips 3000-3039 (40/40) before these were run.
#[test]
fn neural_puts_a_space_before_a_call_after_a_long_break() {
    let n = pause_second_call_hits(2000);
    assert!(n >= 37, "{n}/40");
}

/// T13.5: an engine built from data already in memory gives exactly the events of the engine that
/// reads the same data from files (neural decoder, context with a callsign book).
#[test]
fn with_parts_equals_new() {
    use cw_engine::{scorer_from_parts, ContextConfig, ContextProfile, EngineParts};
    use std::sync::Arc;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let model_dir = root.join("models/cw-v1-s-v6");
    let lm_path = root.join("models/lm-v1.json");
    let dir = cw_testkit::temp_dir().join(format!("cw-with-parts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let scp_path = dir.join("MASTER.SCP");
    std::fs::write(&scp_path, "# test\nSP9ABC\nDL1XYZ\nW1AW\n").unwrap();
    let context = ContextConfig {
        lm_path: lm_path.clone(),
        scp_path: Some(scp_path.clone()),
        active_path: None,
        lm_weight: 0.1,
        call_bonus: 4.0,
        profile: ContextProfile::General,
        cty_path: None,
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
        second: None,
    };
    let config = EngineConfig {
        rtty: None,
        decoder: DecoderKind::Neural {
            model_dir: model_dir.clone(),
        },
        context: Some(context.clone()),
        ..cfg(8000, Mode::Fixed { freq_hz: 600.0 })
    };
    let (audio, _) = render(&scenario(TEXT, 20.0, 600.0, 10.0));
    let from_files = run(config.clone(), &audio, &blocks(&audio));

    // the same data, handed over as bytes
    let meta = std::fs::read_to_string(model_dir.join("model.json")).unwrap();
    let onnx = std::fs::read(model_dir.join("model.onnx")).unwrap();
    let model = Arc::new(cw_decode::Model::from_bytes(&meta, &onnx).unwrap());
    let lm = cw_lang::NgramModel::from_json(&std::fs::read_to_string(&lm_path).unwrap()).unwrap();
    let book = cw_lang::CallBook::from_bytes(&std::fs::read(&scp_path).unwrap());
    let scorer = scorer_from_parts(&context, lm, Some(&book)).unwrap();
    let parts = EngineParts {
        model: Some(model),
        scorer: Some(scorer),
        book: Some(Arc::new(book)),
        cty: None,
        memory: None,
        ..EngineParts::default()
    };
    let mut e = Engine::with_parts(config, parts).unwrap();
    let mut from_parts = Vec::new();
    for b in blocks(&audio) {
        e.push_audio(b, &mut from_parts);
    }
    e.finish(&mut from_parts);
    std::fs::remove_dir_all(&dir).ok();

    let chars = chars_of(&from_files, 0);
    assert!(
        chars.len() > 15,
        "the clip must decode to something: {chars:?}"
    );
    assert_eq!(chars, chars_of(&from_parts, 0), "Char events");
    assert!(
        from_files.iter().any(|e| matches!(
            e,
            EngineEvent::CallCandidate(c) if c.text == "SP9ABC"
        )),
        "the book is in use"
    );
    // every event, field by field (`Debug` prints floats exactly)
    let dump = |ev: &[EngineEvent]| ev.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>();
    assert_eq!(dump(&from_files), dump(&from_parts));
}

#[test]
fn with_parts_needs_a_model_for_the_neural_decoder_and_ignores_it_for_classic() {
    use cw_engine::EngineParts;
    let neural = neural_cfg(Mode::Fixed { freq_hz: 600.0 });
    assert!(matches!(
        Engine::with_parts(neural, EngineParts::default()),
        Err(cw_engine::EngineError::Model(_))
    ));
    // a bad sample rate is refused as in `new`
    assert!(Engine::with_parts(
        cfg(12345, Mode::Fixed { freq_hz: 600.0 }),
        EngineParts::default()
    )
    .is_err());
    // the classic decoder runs without parts and ignores a model that is handed over
    let (audio, _) = render(&scenario(TEXT, 20.0, 600.0, 20.0));
    let model = std::sync::Arc::new(cw_decode::Model::load(&tiny_model()).unwrap());
    let parts = EngineParts {
        model: Some(model),
        ..Default::default()
    };
    let mut e = Engine::with_parts(cfg(8000, Mode::Fixed { freq_hz: 600.0 }), parts).unwrap();
    let mut ev = Vec::new();
    e.push_audio(&audio, &mut ev);
    e.finish(&mut ev);
    let classic = run(cfg(8000, Mode::Fixed { freq_hz: 600.0 }), &audio, &[]);
    assert_eq!(chars_of(&ev, 0), chars_of(&classic, 0));
}

/// `(channel, opening time, frequency)` of every `ChannelOpened`.
fn opened(ev: &[EngineEvent]) -> Vec<(u32, f64, f64)> {
    ev.iter()
        .filter_map(|e| match e {
            EngineEvent::ChannelOpened {
                channel,
                time_s,
                freq_hz,
            } => Some((*channel, *time_s, *freq_hz)),
            _ => None,
        })
        .collect()
}

#[test]
fn single_reopened_channel_starts_with_the_lookback_and_keeps_the_first_character() {
    // T37.1: a call 80 Hz off the target after 6 s of noise (detector warmed up); the channel
    // is reopened on the track about 0.3 s after the first element, so without the look-back
    // the first character was lost
    let mut sc = scenario("SP9ABC 5NN", 25.0, 680.0, 15.0);
    sc.lead_in_s = 6.0;
    sc.lead_out_s = 3.0;
    let (audio, labels) = render(&sc);
    let t_first = labels.chars[0].t_start;
    let mode = Mode::Single {
        target_hz: 600.0,
        capture_hz: 100.0,
    };
    let ev = run(cfg(8000, mode.clone()), &audio, &[]);
    let op = opened(&ev);
    assert_eq!(op.len(), 2, "{op:?}");
    let (id, t_open, f) = op[1];
    assert!((f - 680.0).abs() < 10.0, "{op:?}");
    assert!(t_open < t_first, "opened at {t_open}, signal at {t_first}");
    assert_eq!(
        text_of(&ev, id).trim(),
        "SP9ABC 5NN",
        "{:?}",
        text_of(&ev, id)
    );
    // the same for any block split
    let split = run(cfg(8000, mode), &audio, &blocks(&audio));
    assert_eq!(opened(&split), op);
    assert_eq!(text_of(&split, id), text_of(&ev, id));
}

#[test]
fn single_reopened_channel_does_not_repeat_the_closed_channels_text() {
    // T37.1: station A 70 Hz above the target stops; 1 s later station B, nearer the target,
    // starts. The channel moves from A to B; B's channel replays the look-back only after A's
    // last character, so A's call is not decoded again and B's call is whole
    let a = "TU DL1XYZ TEST";
    let d_a = cw_sim::textgen::keyed_duration_s(a, 25.0, 3.0, 7.0);
    let mut sc = scenario("SP9ABC 5NN", 25.0, 620.0, 15.0);
    sc.lead_in_s = 5.0 + d_a + 1.0;
    sc.lead_out_s = 3.0;
    sc.qrm.push(QrmStation {
        station: station(a, 25.0, 670.0),
        rel_db: 0.0,
        start_s: 5.0,
    });
    let (audio, _) = render(&sc);
    let mode = Mode::Single {
        target_hz: 600.0,
        capture_hz: 100.0,
    };
    let ev = run(cfg(8000, mode), &audio, &[]);
    let op = opened(&ev);
    let b = op
        .iter()
        .rev()
        .find(|o| (o.2 - 620.0).abs() < 10.0)
        .unwrap_or_else(|| panic!("{op:?}"));
    let b_text = text_of(&ev, b.0);
    assert_eq!(b_text.trim(), "SP9ABC 5NN", "{b_text:?}");
    let all: String = op
        .iter()
        .map(|o| text_of(&ev, o.0))
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(all.matches("DL1XYZ").count(), 1, "{all:?}");
    assert_eq!(all.matches("SP9ABC").count(), 1, "{all:?}");
}

#[test]
fn a_stream_that_ends_right_after_the_last_element_keeps_its_last_character() {
    // T37.4: the model looks about 0.4 s ahead; a file cut at the end of the last element lost
    // its last character (`CQ TEST SP9ABC` -> `CQ TEST SP9AB`) until the end of the stream fed
    // the channels a short tail of background noise
    let mut sc = scenario("CQ TEST SP9ABC", 25.0, 650.0, 10.0);
    sc.lead_out_s = 1.0;
    let (audio, labels) = render(&sc);
    let end = labels.chars.last().unwrap().t_end;
    let cut = &audio[..(end * 8000.0).round() as usize];
    let dir = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../models/cw-v1-s-v6"
    ));
    let neural = |mode| EngineConfig {
        decoder: DecoderKind::Neural {
            model_dir: dir.clone(),
        },
        ..cfg(8000, mode)
    };
    let ev = run(neural(Mode::Fixed { freq_hz: 650.0 }), cut, &blocks(cut));
    assert_eq!(
        text_of(&ev, 0).trim(),
        "CQ TEST SP9ABC",
        "{:?}",
        text_of(&ev, 0)
    );
    // the same for another split of the input, and nothing from a stream of noise only
    let again = run(neural(Mode::Fixed { freq_hz: 650.0 }), cut, &[]);
    assert_eq!(text_of(&again, 0), text_of(&ev, 0));
    let mut quiet = scenario("", 25.0, 650.0, 10.0);
    quiet.min_content_s = 3.0;
    let (noise, _) = render(&quiet);
    let ev = run(neural(Mode::Fixed { freq_hz: 650.0 }), &noise, &[]);
    assert!(text_of(&ev, 0).trim().is_empty(), "{:?}", text_of(&ev, 0));
    // digital silence gets no noise tail (nothing to measure the background from)
    let ev = run(
        neural(Mode::Fixed { freq_hz: 650.0 }),
        &vec![0.0f32; 16000],
        &[],
    );
    assert!(text_of(&ev, 0).trim().is_empty());
}

#[test]
fn context_parts_hold_what_the_context_needs_and_nothing_else() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    // general profile, no callsign book: only the scorer, and no country file even if one is named
    let mut c = context_cfg(None);
    c.cty_path = Some(root.join("databases/cty.dat"));
    let p = cw_engine::load_context_parts(&c).unwrap();
    assert!(p.scorer.is_some() && p.book.is_none() && p.cty.is_none() && p.model.is_none());
    // with a book
    let p = cw_engine::load_context_parts(&context_cfg(Some(root.join("testdata/scp/MASTER.SCP"))))
        .unwrap();
    assert!(p.scorer.is_some() && p.book.is_some() && p.cty.is_none());
    // contest with a zone field: the country file is read, when it is named
    let mut z = context_cfg(None);
    z.profile = cw_engine::ContextProfile::from_options("contest", Some("zone"), None).unwrap();
    assert!(cw_engine::load_context_parts(&z).unwrap().cty.is_none());
    z.cty_path = Some(root.join("databases/cty.dat"));
    assert!(cw_engine::load_context_parts(&z).unwrap().cty.is_some());
    // a file that is not there is an error that names it
    z.cty_path = Some("no/such/cty.dat".into());
    let e = cw_engine::load_context_parts(&z).err().unwrap().to_string();
    assert!(e.contains("no/such/cty.dat"), "{e}");
}

/// T38.4, stage 4: the memory the first channel starts with (`EngineParts::memory`) comes out of the
/// engine after `finish` (`take_context_memory`), once; with the memory off there is none.
#[test]
fn the_context_memory_comes_in_with_the_parts_and_goes_out_after_finish() {
    use cw_core::decoder::ChannelMemory;
    use cw_engine::{scorer_from_parts, EngineParts};
    use std::sync::Arc;
    let dir = cw_testkit::temp_dir().join(format!("cw-engine-memory-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let scp = dir.join("MASTER.SCP");
    std::fs::write(&scp, "# test\nSP9ABC\nDL1XYZ\n").unwrap();
    let mut context = context_cfg(Some(scp.clone()));
    context.memory = true;
    let config = EngineConfig {
        context: Some(context.clone()),
        ..neural_cfg(Mode::Fixed { freq_hz: 600.0 })
    };
    let model = Arc::new(cw_decode::Model::load(&tiny_model()).unwrap());
    let lm = cw_lang::NgramModel::from_json(&std::fs::read_to_string(lm_path()).unwrap()).unwrap();
    let book = cw_lang::CallBook::from_bytes(&std::fs::read(&scp).unwrap());
    let scorer = scorer_from_parts(&context, lm, Some(&book)).unwrap();
    let handed_in = ChannelMemory {
        words: vec![(1.0, "SP9ABC".to_string())],
    };
    let parts = || EngineParts {
        model: Some(model.clone()),
        scorer: Some(scorer.clone()),
        book: Some(Arc::new(book.clone())),
        cty: None,
        memory: Some(handed_in.clone()),
        ..EngineParts::default()
    };

    let mut e = Engine::with_parts(config.clone(), parts()).unwrap();
    let mut ev = Vec::new();
    e.push_audio(&vec![0.0f32; 8000], &mut ev); // one second of silence: no transmission ends
    e.finish(&mut ev);
    let out = e
        .take_context_memory()
        .expect("the memory of the closed channel");
    assert!(out.words.contains(&(1.0, "SP9ABC".to_string())), "{out:?}");
    assert_eq!(e.take_context_memory(), None, "handed out once");

    // the memory off: the parts' memory is not used and nothing comes out
    let mut off = context.clone();
    off.memory = false;
    let config_off = EngineConfig {
        context: Some(off),
        ..config
    };
    let mut e = Engine::with_parts(config_off, parts()).unwrap();
    e.push_audio(&vec![0.0f32; 8000], &mut ev);
    e.finish(&mut ev);
    assert_eq!(e.take_context_memory(), None);
    std::fs::remove_dir_all(&dir).ok();
}

/// T38.4, stage 4: the expedition call of a DX profile is what the memory never takes (upper case, as
/// the callsign book keeps it); the other profiles have none.
#[test]
fn dx_expedition_call_is_upper_case_and_only_for_dx() {
    use cw_engine::engine::dx_expedition_call;
    use cw_engine::ContextProfile;
    assert_eq!(
        dx_expedition_call(&ContextProfile::Dx {
            dx_call: Some(" 3y0x ".to_string())
        }),
        Some("3Y0X".to_string())
    );
    assert_eq!(
        dx_expedition_call(&ContextProfile::Dx { dx_call: None }),
        None
    );
    assert_eq!(dx_expedition_call(&ContextProfile::General), None);
}

#[test]
fn a_multi_channel_reports_the_snr_of_its_track_and_a_fixed_channel_none() {
    let sc = scenario(
        &long_text("CQ CQ DE SP9ABC SP9ABC K", 6),
        22.0,
        1000.0,
        25.0,
    );
    let (audio, _) = render(&sc);
    let snr_of = |mode: Mode| {
        let mut e = Engine::new(cfg(8000, mode)).unwrap();
        let mut ev = Vec::new();
        let mut seen: Vec<Option<f32>> = Vec::new();
        for blk in audio.chunks(800) {
            e.push_audio(blk, &mut ev);
            seen.extend(e.channels().iter().map(|c| c.snr_db));
        }
        seen
    };
    let multi = snr_of(Mode::Multi { max_channels: 4 });
    let got: Vec<f32> = multi.iter().flatten().copied().collect();
    assert!(!got.is_empty(), "a channel with a track reports an SNR");
    // 25 dB in 2.5 kHz is a clear tone: the peak-to-floor ratio of the track is well above the detection threshold
    assert!(got.iter().all(|v| v.is_finite() && *v > 4.0), "{got:?}");
    let fixed = snr_of(Mode::Fixed { freq_hz: 1000.0 });
    assert!(
        !fixed.is_empty() && fixed.iter().all(Option::is_none),
        "{fixed:?}"
    );
}

/// Runs `audio` in blocks of 1024 samples through an engine with `cfg`; with `settle` the engine
/// is asked to `settle_context` after every block.
fn run_blocks_settling(cfg: EngineConfig, audio: &[f32], settle: bool) -> Vec<EngineEvent> {
    let mut e = Engine::new(cfg).unwrap();
    let mut ev = Vec::new();
    for b in audio.chunks(1024) {
        e.push_audio(b, &mut ev);
        if settle {
            e.settle_context(&mut ev);
        }
    }
    e.finish(&mut ev);
    ev
}

/// Everything about the revisions of an event list that the engine promises: stream times, texts,
/// alternatives and tokens, in order.
fn revisions_of(ev: &[EngineEvent]) -> Vec<String> {
    ev.iter()
        .filter_map(|e| match e {
            EngineEvent::Revision { .. } => Some(format!("{e:?}")),
            _ => None,
        })
        .collect()
}

#[test]
fn settling_the_context_changes_no_character_and_no_revision() {
    // three transmissions with long silences between them: their searches run while the audio goes on
    let (one, _) = render(&scenario(TEXT, 20.0, 600.0, 20.0));
    let gap = vec![0.0f32; 8000 * 4];
    let mut audio = Vec::new();
    for _ in 0..3 {
        audio.extend_from_slice(&one);
        audio.extend_from_slice(&gap);
    }
    let scp = cw_testkit::temp_dir().join(format!("cw-engine-scp-s-{}.txt", std::process::id()));
    std::fs::write(&scp, "# test\nSP9ABC\nDL1XYZ\n").unwrap();
    let cfg = || EngineConfig {
        rtty: None,
        context: Some(context_cfg(Some(scp.clone()))),
        ..neural_cfg(Mode::Fixed { freq_hz: 600.0 })
    };
    let plain = run_blocks_settling(cfg(), &audio, false);
    let settled = run_blocks_settling(cfg(), &audio, true);
    let again = run_blocks_settling(cfg(), &audio, true);
    std::fs::remove_file(&scp).ok();
    assert!(
        revisions_of(&plain).len() >= 2,
        "{} revisions",
        revisions_of(&plain).len()
    );
    assert_eq!(chars_of(&plain, 0), chars_of(&settled, 0));
    assert_eq!(revisions_of(&plain), revisions_of(&settled));
    // with the settling the whole event list is the same every time
    assert_eq!(format!("{settled:?}"), format!("{again:?}"));
}

#[test]
fn settling_a_decoder_without_context_does_nothing() {
    let (audio, _) = render(&scenario(TEXT, 20.0, 600.0, 20.0));
    let plain = run_blocks_settling(neural_cfg(Mode::Fixed { freq_hz: 600.0 }), &audio, false);
    let settled = run_blocks_settling(neural_cfg(Mode::Fixed { freq_hz: 600.0 }), &audio, true);
    assert_eq!(format!("{plain:?}"), format!("{settled:?}"));
    let classic = run_blocks_settling(cfg(8000, Mode::Fixed { freq_hz: 600.0 }), &audio, true);
    assert!(text_of(&classic, 0).contains(WANT));
}
