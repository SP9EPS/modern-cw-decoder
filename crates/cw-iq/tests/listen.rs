#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T43.8, thresholds L1–L3 of `docs/results/plan-t438-sluchanie-toru.md`: the audio of a track that `Listener` gives is what the
//! decoders get (L1), its level is in a listening range (L2), and it is made fast (L3).

use cw_iq::iqfile::{IqHeader, IqReader, IqWriter, SampleFormat};
use cw_iq::job::{IqJob, JobOptions, JobStep};
use cw_iq::listen::{Listener, DEFAULT_PITCH_HZ, DEFAULT_WIDTH_HZ};
use cw_iq::stats::{file_stats, normalization_gain, normalization_level};
use cw_iq::trackdec::{
    load_model, TrackDecoder, DEFAULT_MODEL_DIR, TRACK_PITCH_HZ, TRACK_WIDTH_HZ,
};
use cw_sim::iq::{render_iq, IqScene, IqStation};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn station(offset: f64, text: &str, start_s: f64, snr: f64) -> IqStation {
    IqStation {
        text: text.into(),
        wpm: 22.0,
        offset_hz: offset,
        snr_db: snr,
        start_s,
        repeat_gap_s: Some(1.5),
        carrier: false,
    }
}

fn write(
    dir: &Path,
    name: &str,
    rate: u32,
    secs: f64,
    noise: f64,
    stations: Vec<IqStation>,
) -> PathBuf {
    let sc = IqScene {
        seed: 7,
        sample_rate: rate,
        duration_s: secs,
        noise_dbfs: noise,
        stations,
    };
    let p = dir.join(name);
    let spec = IqHeader {
        sample_rate: rate,
        format: SampleFormat::S16,
        center_hz: Some(7_048_000.0),
        start_unix: Some(1_795_824_000.0),
    };
    let mut w = IqWriter::create(&p, &spec, BTreeMap::new()).unwrap();
    w.write(&render_iq(&sc)).unwrap();
    w.finish().unwrap();
    p
}

fn tmp(name: &str) -> PathBuf {
    let d = cw_testkit::temp_dir().join(format!("cw-iq-listen-{}-{name}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn all_audio(l: &mut Listener, r: &mut IqReader, block: usize) -> Vec<f32> {
    let mut out = Vec::new();
    while !l.finished() {
        out.extend(l.read(r, block).unwrap());
    }
    out
}

fn peak_db(x: &[f32]) -> f64 {
    20.0 * f64::from(x.iter().fold(0f32, |m, v| m.max(v.abs())))
        .max(1e-12)
        .log10()
}

/// L1: the audio without the automatic gain, at the pitch and width of the decoders, decodes to what `iq decode` gives for the track;
/// with the automatic gain and a width of 400 Hz the callsign is the same.
#[test]
fn the_audio_of_a_track_decodes_to_what_iq_decode_gives() {
    let d = tmp("l1");
    let p = write(
        &d,
        "a.wav",
        48_000,
        24.0,
        -50.0,
        vec![
            station(-12_000.0, "CQ CQ CQ DE DL1ABC DL1ABC K", 1.0, 25.0),
            station(6_000.0, "CQ CQ DE OK1ABC OK1ABC K", 2.0, 25.0),
        ],
    );
    let mut reader = IqReader::open(&p).unwrap();
    let stats = file_stats(&mut reader).unwrap();
    let model = load_model(&root().join(DEFAULT_MODEL_DIR)).unwrap();
    let mut job = IqJob::new(
        IqReader::open(&p).unwrap(),
        stats,
        model.clone(),
        JobOptions {
            jobs: 1,
            ..JobOptions::default()
        },
    )
    .unwrap();
    while job.step(1 << 20).unwrap() != JobStep::Done {}
    let out = job.finish();
    let track = out
        .tx
        .iter()
        .find(|t| t.text.contains("DL1ABC"))
        .expect("the decoder reads the callsign");
    let want: String = out
        .tx
        .iter()
        .filter(|t| t.track == track.track)
        .map(|t| t.text.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join(" ");
    let frames = reader.meta().frames;
    // as the decoders: the gain of the file, 600 Hz, 700 Hz
    let gain = normalization_gain(normalization_level(&mut reader).unwrap());
    let mut l = Listener::new(
        48_000,
        frames,
        track.bb_hz,
        0.0,
        TRACK_PITCH_HZ,
        TRACK_WIDTH_HZ,
        Some(gain),
    )
    .unwrap();
    let audio = all_audio(&mut l, &mut reader, 4000);
    let mut dec = TrackDecoder::new(model.clone()).unwrap();
    dec.push(&audio);
    dec.finish();
    let got = dec.text().split_whitespace().collect::<Vec<_>>().join(" ");
    println!("iq decode: {want:?}\nlistener:  {got:?}");
    assert!(got.contains("DL1ABC"), "{got}");
    assert_eq!(got, want, "L1: the same text as iq decode");
    // with the listening settings: the automatic gain, 400 Hz
    let mut l = Listener::new(
        48_000,
        frames,
        track.bb_hz,
        0.0,
        DEFAULT_PITCH_HZ,
        DEFAULT_WIDTH_HZ,
        None,
    )
    .unwrap();
    let audio = all_audio(&mut l, &mut reader, 4000);
    let mut dec = TrackDecoder::new(model).unwrap();
    dec.push(&audio);
    dec.finish();
    let got2 = dec.text();
    println!("listening settings: {got2:?}");
    assert!(got2.contains("DL1ABC"), "{got2}");
    std::fs::remove_dir_all(&d).ok();
}

/// The block size does not change the audio; a start in the middle gives the second half (after the filters settle).
#[test]
fn the_audio_does_not_depend_on_the_block_size_and_a_start_time_starts_there() {
    let d = tmp("blocks");
    let p = write(
        &d,
        "b.wav",
        48_000,
        8.0,
        -60.0,
        vec![station(3_000.0, "CQ TEST DE SP9XYZ", 0.5, 30.0)],
    );
    let mut r = IqReader::open(&p).unwrap();
    let frames = r.meta().frames;
    let mut a = Listener::new(48_000, frames, 3_000.0, 0.0, 600.0, 400.0, None).unwrap();
    let mut b = Listener::new(48_000, frames, 3_000.0, 0.0, 600.0, 400.0, None).unwrap();
    let xa = all_audio(&mut a, &mut r, 777);
    let xb = all_audio(&mut b, &mut r, 8000);
    assert_eq!(xa, xb);
    assert!(
        xa.len() > 8000 * 7 && xa.len() <= 8000 * 8 + 400,
        "{}",
        xa.len()
    );
    let mut c = Listener::new(48_000, frames, 3_000.0, 4.0, 600.0, 400.0, None).unwrap();
    assert!((c.position_s() - 4.0).abs() < 1e-9);
    let xc = all_audio(&mut c, &mut r, 4000);
    assert!(
        xc.len() >= 8000 * 4 - 400 && xc.len() <= 8000 * 4 + 400,
        "{}",
        xc.len()
    );
    std::fs::remove_dir_all(&d).ok();
}

/// L2: the peaks of the audio are in -20..-6 dBFS for signals from -80 to -20 dBFS at the input; a track with no signal is not
/// made loud (the gain is limited to 50 dB).
#[test]
fn the_level_of_the_audio_is_in_a_listening_range() {
    let d = tmp("l2");
    for sig in [-80.0, -50.0, -20.0] {
        // the noise 40 dB under the signal, in the whole band
        let p = write(
            &d,
            "c.wav",
            48_000,
            10.0,
            sig - 40.0,
            vec![station(5_000.0, "CQ CQ CQ DE DL1ABC DL1ABC K", 0.5, 40.0)],
        );
        let mut r = IqReader::open(&p).unwrap();
        let frames = r.meta().frames;
        let mut l = Listener::new(48_000, frames, 5_000.0, 0.0, 600.0, 400.0, None).unwrap();
        let audio = all_audio(&mut l, &mut r, 4000);
        let peak = peak_db(&audio[8000 * 2..]);
        println!("signal {sig} dBFS: peak {peak:.1} dBFS");
        assert!((-20.0..=-6.0).contains(&peak), "signal {sig}: peak {peak}");
    }
    // no signal: the noise at -80 dBFS in the band stays under -30 dBFS after the gain
    let p = write(&d, "e.wav", 48_000, 10.0, -80.0, vec![]);
    let mut r = IqReader::open(&p).unwrap();
    let frames = r.meta().frames;
    let mut l = Listener::new(48_000, frames, 5_000.0, 0.0, 600.0, 400.0, None).unwrap();
    let audio = all_audio(&mut l, &mut r, 4000);
    let peak = peak_db(&audio[8000 * 2..]);
    println!(
        "no signal: peak {peak:.1} dBFS (the first {:.1} dBFS)",
        peak_db(&audio[..8000 * 2])
    );
    assert!(peak <= -30.0, "{peak}");
    std::fs::remove_dir_all(&d).ok();
}

/// L3 (measured here in the build of the tests; the figure for the plan is in the note of the task, `release`): the audio of a track of a
/// 96 kHz file is made much faster than real time.
#[test]
fn the_audio_is_made_faster_than_real_time() {
    let d = tmp("l3");
    let p = write(
        &d,
        "f.wav",
        96_000,
        30.0,
        -50.0,
        vec![station(10_000.0, "CQ CQ CQ DE DL1ABC DL1ABC K", 1.0, 25.0)],
    );
    let mut r = IqReader::open(&p).unwrap();
    let frames = r.meta().frames;
    let mut l = Listener::new(96_000, frames, 10_000.0, 0.0, 600.0, 400.0, None).unwrap();
    let t0 = std::time::Instant::now();
    let audio = all_audio(&mut l, &mut r, 8000);
    let wall = t0.elapsed().as_secs_f64();
    let times = 30.0 / wall;
    println!(
        "30 s of 96 kHz in {wall:.3} s: {times:.0}x real time ({} samples)",
        audio.len()
    );
    assert!(times >= 20.0, "{times}x");
    std::fs::remove_dir_all(&d).ok();
}
