#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T7.3 acceptance: the automatic draft of a synthetic recording with two stations.

use cw_engine::annotation::{AnnotateConfig, Annotator, Segment};
use cw_engine::DecoderKind;
use cw_sim::fading::Fading;
use cw_sim::keying::Fist;
use cw_sim::render::render;
use cw_sim::rx::RxParams;
use cw_sim::scenario::{QrmStation, Scenario, Station};
use cw_sim::textgen::keyed_duration_s;
use cw_sim::tx::TxParams;

fn station(text: &str, wpm: f64, freq: f64) -> Station {
    Station {
        text: text.into(),
        fist: Fist::machine(wpm),
        tx: TxParams::clean(freq),
        fading: Fading::None,
    }
}

const A: &str = "CQ TEST SP9ABC SP9ABC TEST";
const B: &str = "DL1XYZ 5NN 14 TU";

/// Station A at 600 Hz from `lead_in` s, station B at 900 Hz from `b_start` s.
fn two_stations(lead_in: f64, b_start: f64) -> (Vec<f32>, f64, f64) {
    let sc = Scenario {
        seed: 3,
        lead_in_s: lead_in,
        lead_out_s: 3.0,
        min_content_s: 0.0,
        primary: station(A, 24.0, 600.0),
        callsigns: vec![],
        snr_db: 15.0,
        qrm: vec![QrmStation {
            station: station(B, 20.0, 900.0),
            rel_db: 0.0,
            start_s: b_start,
        }],
        qrn: vec![],
        carriers: vec![],
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    let (audio, labels) = render(&sc);
    let a_end = labels.chars.last().unwrap().t_end;
    (audio, labels.chars[0].t_start, a_end)
}

fn annotate(audio: &[f32]) -> Vec<Segment> {
    let mut a = Annotator::new(&AnnotateConfig {
        sample_rate: 8000,
        decoder: DecoderKind::Classic,
        max_channels: 16,
    })
    .unwrap();
    for b in audio.chunks(1024) {
        a.push(b);
    }
    a.finish()
}

#[test]
fn two_stations_give_segments_at_their_frequencies_and_times() {
    let b_start = 6.0;
    let (audio, a0, a1) = two_stations(5.0, b_start);
    let b_end = b_start + keyed_duration_s(B, 20.0, 3.0, 7.0);
    let segs = annotate(&audio);
    let near = |f: f64| -> Vec<&Segment> {
        segs.iter()
            .filter(|s| (s.freq_hz - f).abs() <= 10.0)
            .collect()
    };
    let (sa, sb) = (near(600.0), near(900.0));
    assert_eq!((sa.len(), sb.len()), (1, 1), "{segs:#?}");
    assert_eq!(segs.len(), 2, "{segs:#?}");
    let (sa, sb) = (sa[0], sb[0]);
    // the segment covers the transmission (margin 0.5 s) within 1 s
    assert!(
        (sa.t_start - (a0 - 0.5)).abs() <= 1.0,
        "A start {} vs {a0}",
        sa.t_start
    );
    assert!(
        (sa.t_end - (a1 + 0.5)).abs() <= 1.0,
        "A end {} vs {a1}",
        sa.t_end
    );
    assert!(
        (sb.t_start - (b_start - 0.5)).abs() <= 1.0,
        "B start {} vs {b_start}",
        sb.t_start
    );
    assert!(
        (sb.t_end - (b_end + 0.5)).abs() <= 1.0,
        "B end {} vs {b_end}",
        sb.t_end
    );
    // `Multi` confirms a station about 0.8 s after it starts; the look-back buffer (T14.2) gives
    // the new channel the audio before that, so the whole text is decoded
    assert_eq!(sa.auto_text, A);
    assert_eq!(sb.auto_text, B);
    for s in [sa, sb] {
        assert_eq!(s.status, "auto");
        assert_eq!(s.text, s.auto_text);
        assert!(s.level.is_some_and(|l| l > 4.0), "{:?}", s.level);
    }
}

/// T7.3a: the second pass (`Fixed` at each segment's frequency, from a little earlier) gives the
/// whole text and the true start.
#[test]
fn second_pass_recovers_the_start_of_each_transmission() {
    use cw_engine::annotation::Refiner;
    let b_start = 6.0;
    let (audio, a0, _) = two_stations(5.0, b_start);
    let segs = annotate(&audio);
    assert_eq!(segs.len(), 2, "{segs:#?}");
    let mut r = Refiner::new(8000, DecoderKind::Classic).unwrap();
    let mut out = Vec::new();
    for i in 0..segs.len() {
        let t0 = Refiner::preroll_start(&segs, i);
        let first = (t0 * 8000.0) as usize;
        let last = ((segs[i].t_end * 8000.0) as usize).min(audio.len());
        out.push(r.refine(&segs[i], &audio[first..last], first as f64 / 8000.0));
    }
    let a = out
        .iter()
        .find(|s| (s.freq_hz - 600.0).abs() <= 10.0)
        .unwrap();
    let b = out
        .iter()
        .find(|s| (s.freq_hz - 900.0).abs() <= 10.0)
        .unwrap();
    assert!(a.auto_text.starts_with("CQ TEST SP9ABC"), "{}", a.auto_text);
    assert!(b.auto_text.starts_with("DL1XYZ 5NN 14"), "{}", b.auto_text);
    assert!(
        (a.t_start - (a0 - 0.5)).abs() <= 0.3,
        "A start {} vs {}",
        a.t_start,
        a0 - 0.5
    );
    assert!(
        (b.t_start - (b_start - 0.5)).abs() <= 0.3,
        "B start {} vs {}",
        b.t_start,
        b_start - 0.5
    );
    for (s, o) in out.iter().zip(&segs) {
        assert_eq!(s.text, s.auto_text);
        assert_eq!(s.level, o.level, "level kept from the first pass");
        assert!(s.t_end >= o.t_end - 1.0 && s.t_start < s.t_end);
    }
}

/// T21.0: the draft start is the key-down time minus the margin for both decoders. The neural
/// decoder stamps a character at its end, the classic one at its start; the correction of the
/// first character applies to the neural one only. Measured: neural +0.13..+0.22 s from
/// (key - 0.5) (the stamp latency), tolerance here 0.3 s; the old rule (no correction) gave
/// +0.66 s for a transmission that starts with `C` at 20 WPM, outside it.
#[test]
fn neural_draft_starts_at_the_key_down_time() {
    let model_dir = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../models/cw-v1-s-v6"
    ));
    for (text, wpm) in [(A, 20.0), (B, 28.0)] {
        let sc = Scenario {
            seed: 3,
            lead_in_s: 5.0,
            lead_out_s: 3.0,
            min_content_s: 0.0,
            primary: station(text, wpm, 600.0),
            callsigns: vec![],
            snr_db: 15.0,
            qrm: vec![],
            qrn: vec![],
            carriers: vec![],
            rx: RxParams::default(),
            tune_err_hz: 0.0,
            noise: Default::default(),
        };
        let (audio, labels) = render(&sc);
        let key = labels.chars[0].t_start;
        let mut a = Annotator::new(&AnnotateConfig {
            sample_rate: 8000,
            decoder: DecoderKind::Neural {
                model_dir: model_dir.clone(),
            },
            max_channels: 16,
        })
        .unwrap();
        for b in audio.chunks(1024) {
            a.push(b);
        }
        let segs = a.finish();
        assert_eq!(segs.len(), 1, "{segs:#?}");
        let d = segs[0].t_start - (key - 0.5);
        assert!(
            d.abs() <= 0.3,
            "{text}: start {} key {key}",
            segs[0].t_start
        );
    }
}
