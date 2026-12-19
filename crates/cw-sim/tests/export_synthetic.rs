//! Writes clips of `synthetic-v1` as `seg-NNNNNN.wav` + `.json` (labels) for `cw-cli bench --suite
//! real:DIR`, so that other tools (`tools/aac/roundtrip.sh`) can process the same audio. Not part
//! of the normal test run: `CW_EXPORT_DIR=DIR cargo test -p cw-sim --test export_synthetic -- --ignored`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_sim::bench::{bench_scenario, BenchCond};
use cw_sim::render::render;

/// The clips: condition `awgn`, SNR 0..20 dB (grid steps 4..9), 3 speeds, 14 clips each (210); the
/// first 200 are written. Lower SNRs are left out: the classic decoder only writes noise there.
#[test]
#[ignore]
fn export_two_hundred_synthetic_v1_clips() {
    let dir = std::path::PathBuf::from(std::env::var("CW_EXPORT_DIR").expect("CW_EXPORT_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let mut n = 0;
    'all: for clip in 0..14u32 {
        for snr in 4..9 {
            for wpm in 0..3 {
                if n == 200 {
                    break 'all;
                }
                let (audio, labels) = render(&bench_scenario(BenchCond::Awgn, snr, wpm, clip));
                let base = dir.join(format!("seg-{n:06}"));
                cw_sim::wav::write_wav_i16(&base.with_extension("wav"), &audio, 8000).unwrap();
                std::fs::write(
                    base.with_extension("json"),
                    serde_json::to_string(&labels).unwrap(),
                )
                .unwrap();
                n += 1;
            }
        }
    }
    assert_eq!(n, 200);
}
