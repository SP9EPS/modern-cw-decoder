#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Engine tests for the fixed-frequency RTTY channel (T36.10, partial: no context, no revisions).

use cw_core::decoder::chars_to_string;
use cw_core::token;
use cw_engine::{DecoderKind, Engine, EngineConfig, EngineEvent, Mode};
use cw_rtty::{decode_clip, Decision, RttyConfig};
use cw_sim::rtty::{render, RttyScenario};
use cw_testkit::blocks;

const TEXT: &str = "CQ TEST DE SP9ABC SP9ABC K";

fn rtty_cfg(config: RttyConfig) -> EngineConfig {
    EngineConfig {
        sample_rate: 8000,
        mode: Mode::Single {
            target_hz: 600.0,
            capture_hz: 100.0,
        },
        decoder: DecoderKind::Classic,
        afc: true,
        emit_spectrum: false,
        capture_features: false,
        context: None,
        rtty: Some(config),
    }
}

fn chars_text(ev: &[EngineEvent], channel: u32) -> String {
    let chars: Vec<_> = ev
        .iter()
        .filter_map(|e| match e {
            EngineEvent::Char { channel: c, ch } if *c == channel => Some(ch.clone()),
            _ => None,
        })
        .collect();
    chars_to_string(&chars)
}

#[test]
fn clean_clip_decodes_to_reference_text() {
    let (audio, labels) = render(&RttyScenario::clean(TEXT, 1)).unwrap();
    let want = token::decode(&labels.tokens);
    let mut e = Engine::new(rtty_cfg(RttyConfig::default())).unwrap();
    let mut ev = Vec::new();
    for b in blocks(&audio) {
        e.push_audio(b, &mut ev);
    }
    e.finish(&mut ev);
    let opened: Vec<_> = ev
        .iter()
        .filter(|e| matches!(e, EngineEvent::ChannelOpened { .. }))
        .collect();
    assert_eq!(opened.len(), 1);
    assert_eq!(chars_text(&ev, 0).trim(), want.trim());
}

#[test]
fn channels_report_centre_without_speed() {
    let e = Engine::new(rtty_cfg(RttyConfig::default())).unwrap();
    let ch = e.channels();
    assert_eq!(ch.len(), 1);
    assert!((ch[0].freq_hz - RttyConfig::default().center_hz).abs() < 1e-9);
    assert!(ch[0].wpm.is_none());
}

#[test]
fn the_mode_is_forced_to_the_centre_and_set_mode_is_ignored() {
    let mut e = Engine::new(rtty_cfg(RttyConfig::default())).unwrap();
    let mut ev = Vec::new();
    e.set_mode(Mode::Multi { max_channels: 4 }, &mut ev);
    assert!(ev
        .iter()
        .all(|x| !matches!(x, EngineEvent::ChannelClosed { .. })));
    let ch = e.channels();
    assert_eq!(ch.len(), 1);
    assert!((ch[0].freq_hz - RttyConfig::default().center_hz).abs() < 1e-9);
}

#[test]
fn the_worker_retunes_by_closing_the_old_channel_and_opening_a_new_one() {
    use cw_engine::{Command, Worker};
    struct Silence(usize);
    impl cw_engine::AudioSource for Silence {
        fn read(&mut self, buf: &mut [f32]) -> usize {
            let n = buf.len().min(self.0);
            buf[..n].fill(0.0);
            self.0 -= n;
            std::thread::sleep(std::time::Duration::from_millis(1));
            n
        }
        fn is_finished(&self) -> bool {
            self.0 == 0
        }

        fn take_discontinuity(&mut self) -> bool {
            false
        }

        fn take_hole(&mut self) -> Option<f64> {
            None
        }
    }
    let (worker, events) =
        Worker::spawn(rtty_cfg(RttyConfig::default()), Box::new(Silence(80_000))).unwrap();
    let new_centre = 1800.0;
    worker.send(Command::SetRtty(Some(RttyConfig {
        center_hz: new_centre,
        ..RttyConfig::default()
    })));
    let mut opened = Vec::new();
    let mut closed = 0;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while std::time::Instant::now() < deadline {
        match events.recv_timeout(std::time::Duration::from_millis(50)) {
            Ok(EngineEvent::ChannelOpened { freq_hz, .. }) => opened.push(freq_hz),
            Ok(EngineEvent::ChannelClosed { .. }) => closed += 1,
            Ok(_) => {}
            Err(_) => {
                if opened.len() >= 2 && closed >= 1 {
                    break;
                }
            }
        }
    }
    worker.send(Command::Stop);
    assert_eq!(
        opened.first().copied(),
        Some(RttyConfig::default().center_hz)
    );
    assert!(opened.contains(&new_centre), "{opened:?}");
    assert!(closed >= 1);
}

#[test]
fn an_invalid_rtty_config_is_an_error() {
    let bad = RttyConfig {
        baud: -1.0,
        ..RttyConfig::default()
    };
    assert!(Engine::new(rtty_cfg(bad)).is_err());
}

#[test]
fn rtty_loads_no_neural_model() {
    let mut cfg = rtty_cfg(RttyConfig::default());
    cfg.decoder = DecoderKind::Neural {
        model_dir: "does/not/exist".into(),
    };
    assert!(Engine::new(cfg).is_ok(), "the CW decoder is not built");
}

#[test]
fn tune_closes_the_old_channel_opens_a_new_one_and_keeps_the_timeline() {
    let mut e = Engine::new(rtty_cfg(RttyConfig::default())).unwrap();
    let mut ev = Vec::new();
    e.push_audio(&vec![0.0f32; 4000], &mut ev);
    let new_centre = 1800.0;
    let config = RttyConfig {
        center_hz: new_centre,
        ..RttyConfig::default()
    };
    ev.clear();
    e.tune_rtty(config, &mut ev).unwrap();
    assert_eq!(
        ev.iter()
            .filter(|x| matches!(x, EngineEvent::ChannelClosed { channel: 0, .. }))
            .count(),
        1
    );
    let opened = ev.iter().find_map(|x| match x {
        EngineEvent::ChannelOpened {
            channel,
            freq_hz,
            time_s,
        } if *channel != 0 => Some((*freq_hz, *time_s)),
        _ => None,
    });
    let (freq, time) = opened.unwrap();
    assert_eq!(freq, new_centre);
    assert!((time - 0.5).abs() < 0.02, "continues at 0.5 s: {time}");
    let ch = e.channels();
    assert_eq!(ch.len(), 1);
    assert!((ch[0].freq_hz - new_centre).abs() < 1e-9);
}

#[test]
fn tune_rejects_an_invalid_config_and_a_cw_engine() {
    let mut e = Engine::new(rtty_cfg(RttyConfig::default())).unwrap();
    let bad = RttyConfig {
        baud: -1.0,
        ..RttyConfig::default()
    };
    assert!(e.tune_rtty(bad, &mut Vec::new()).is_err());
    assert!((e.channels()[0].freq_hz - 2210.0).abs() < 1e-9, "unchanged");
    let mut cfg = rtty_cfg(RttyConfig::default());
    cfg.rtty = None;
    let mut cw = Engine::new(cfg).unwrap();
    assert!(cw
        .tune_rtty(RttyConfig::default(), &mut Vec::new())
        .is_err());
}

#[test]
fn carriage_return_and_line_feed_are_spaces_that_break_the_line() {
    let mut sc = RttyScenario::clean(TEXT, 3);
    sc.tx.crlf = true;
    let (audio, labels) = render(&sc).unwrap();
    let mut e = Engine::new(rtty_cfg(RttyConfig::default())).unwrap();
    let mut ev = Vec::new();
    for b in blocks(&audio) {
        e.push_audio(b, &mut ev);
    }
    e.finish(&mut ev);
    let breaks = ev
        .iter()
        .filter(|e| matches!(e, EngineEvent::Char { ch, .. } if ch.line_break))
        .count();
    assert!(breaks >= 2, "CR LF came out as {breaks} line breaks");
    // the breaks are spaces: the text (and so the CER) is the same as without them
    assert!(ev.iter().all(|e| match e {
        EngineEvent::Char { ch, .. } => !ch.line_break || ch.token == token::SPACE,
        _ => true,
    }));
    assert_eq!(
        chars_text(&ev, 0)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
        token::decode(&labels.tokens).trim()
    );
    // the TNC text ends the line there
    let mut sink = cw_engine::text_sink::AsciiLineSink::with_pause(None);
    let mut out = Vec::new();
    for e in &ev {
        cw_engine::text_sink::write_event(&mut sink, e, &mut out).unwrap();
    }
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("CQ TEST DE SP9ABC SP9ABC K"), "{text:?}");
    assert!(text.ends_with("\r\n"), "{text:?}");
}

/// The receiver reads by the default tone rule, `set_rtty_decision` changes it, also for the channels opened by a later tuning.
#[test]
fn tone_rule_is_the_default_until_it_is_set() {
    let mut sc = RttyScenario::clean(TEXT, 5);
    sc.snr_db = Some(-6.0);
    let (audio, _) = render(&sc).unwrap();
    let config = RttyConfig::default();
    let read = |rule: Option<Decision>, tune: bool| {
        let mut e = Engine::new(rtty_cfg(config.clone())).unwrap();
        if let Some(rule) = rule {
            e.set_rtty_decision(rule).unwrap();
        }
        let mut ev = Vec::new();
        if tune {
            e.tune_rtty(config.clone(), &mut ev).unwrap();
        }
        for b in blocks(&audio) {
            e.push_audio(b, &mut ev);
        }
        e.finish(&mut ev);
        ev.iter()
            .filter_map(|e| match e {
                EngineEvent::Char { ch, .. } => Some(ch.confidence.to_bits()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let direct = |rule| {
        let (chars, _) = decode_clip(&audio, &config, rule).unwrap();
        chars
            .iter()
            .filter_map(|c| c.decoded())
            .map(|c| c.confidence.to_bits())
            .collect::<Vec<_>>()
    };
    assert_ne!(direct(Decision::Level), direct(Decision::Plain));
    assert_eq!(read(None, false), direct(Decision::Level));
    for tune in [false, true] {
        assert_eq!(
            read(Some(Decision::Plain), tune),
            direct(Decision::Plain),
            "tuned: {tune}"
        );
    }
}

#[test]
fn tone_rule_needs_the_rtty_receiver() {
    let mut cfg = rtty_cfg(RttyConfig::default());
    cfg.rtty = None;
    let mut e = Engine::new(cfg).unwrap();
    assert!(e.set_rtty_decision(Decision::Plain).is_err());
}
