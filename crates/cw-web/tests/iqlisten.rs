#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T43.8: listening on the page (`cw_web::iqlisten`): the audio over the shared bytes of the index is the audio of the native listener
//! on the same file, in blocks of any size.

use cw_iq::iqfile::{IqHeader, IqReader, IqWriter, SampleFormat};
use cw_iq::listen::Listener;
use cw_sim::iq::{render_iq, IqScene, IqStation};
use cw_web::iqlisten::ListenRun;
use cw_web::wideindex::WideIndex;
use std::collections::BTreeMap;

#[test]
fn the_page_listener_gives_the_audio_of_the_native_listener() {
    let sc = IqScene {
        seed: 3,
        sample_rate: 96_000,
        duration_s: 6.0,
        noise_dbfs: -50.0,
        stations: vec![IqStation {
            text: "CQ CQ DE DL1ABC K".into(),
            wpm: 20.0,
            offset_hz: -20_000.0,
            snr_db: 25.0,
            start_s: 0.5,
            repeat_gap_s: Some(1.0),
            carrier: false,
        }],
    };
    let d = cw_testkit::temp_dir().join(format!("cw-web-iqlisten-{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("s.wav");
    let spec = IqHeader {
        sample_rate: 96_000,
        format: SampleFormat::S16,
        center_hz: Some(7_048_000.0),
        start_unix: None,
    };
    let mut w = IqWriter::create(&p, &spec, BTreeMap::new()).unwrap();
    w.write(&render_iq(&sc)).unwrap();
    w.finish().unwrap();
    let bytes = std::fs::read(&p).unwrap();
    let mut idx = WideIndex::new(bytes, "s.wav", None, None).unwrap();
    // an index that is not complete cannot be listened to
    assert!(ListenRun::new(&idx, -20_000.0, 0.0, 600.0, 400.0).is_err());
    while !idx.step(1 << 20) {
        assert!(idx.error().is_empty(), "{}", idx.error());
    }
    // native: the whole audio from 1 s
    let mut reader = IqReader::open(&p).unwrap();
    let frames = reader.meta().frames;
    let mut native = Listener::new(96_000, frames, -20_000.0, 1.0, 600.0, 400.0, None).unwrap();
    let mut want = Vec::new();
    loop {
        let b = native.read(&mut reader, 1000).unwrap();
        if b.is_empty() {
            break;
        }
        want.extend(b);
    }
    // the page: blocks of another size
    let mut run = ListenRun::new(&idx, -20_000.0, 1.0, 600.0, 400.0).unwrap();
    let mut got = Vec::new();
    loop {
        let b = run.read(3333).unwrap();
        if b.is_empty() {
            break;
        }
        got.extend(b);
    }
    assert!(run.finished());
    assert!(got.len() > 30_000, "{}", got.len());
    assert_eq!(got.len(), want.len());
    let worst = got
        .iter()
        .zip(&want)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(worst < 1e-4, "{worst}");
    std::fs::remove_dir_all(&d).ok();
}
