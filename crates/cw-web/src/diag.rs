//! Self-checks the page and the tests can run on data in memory: features of one channel and the
//! comparison of the model with the PyTorch reference (same numbers as `cw-cli selftest`).

use crate::error::WebError;
use cw_core::consts::N_FEAT;
use cw_decode::{parity_check_data, Model};
use cw_dsp::channel::Channel;
use std::sync::Arc;

/// The feature frames (`N_FEAT` values each, flattened) of 8 kHz audio for one channel at
/// `freq_hz`, without AFC (the golden vectors of SPEC §9.5 are made this way).
pub fn channel_features(audio_8k: &[f32], freq_hz: f64) -> Vec<f32> {
    let mut ch = Channel::new(freq_hz, false);
    let mut frames = Vec::new();
    ch.process(audio_8k, &mut frames);
    let mut out = Vec::with_capacity(frames.len() * N_FEAT);
    for f in &frames {
        out.extend_from_slice(f);
    }
    out
}

/// Streams `feats` through the model given as `model.json` text and `model-stream.onnx` bytes and
/// returns the largest absolute difference from the reference `logits` and `key` (the
/// `parity_*.f32` files of the model). Fails when the data does not fit the model.
pub fn model_parity(
    meta_json: &str,
    stream_onnx: &[u8],
    feats: &[f32],
    logits: &[f32],
    key: &[f32],
) -> Result<f32, WebError> {
    let model = Model::from_stream_bytes(meta_json, stream_onnx)
        .map_err(|e| WebError::Assets(format!("model: {e}")))?;
    parity_check_data(Arc::new(model), feats, logits, key)
        .map(|r| r.max_abs_diff)
        .map_err(|e| WebError::Assets(format!("parity: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn f32s(path: &Path) -> Vec<f32> {
        std::fs::read(path)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect()
    }

    #[test]
    fn features_match_the_golden_vectors() {
        let x = f32s(&root().join("testdata/golden/chan_input_8k.f32"));
        let want = f32s(&root().join("testdata/golden/feat_v1_expected.f32"));
        let got = channel_features(&x, 605.0);
        assert_eq!(got.len(), 735 * N_FEAT);
        let worst = got
            .iter()
            .zip(&want)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(worst <= 2e-3, "{worst}");
    }

    #[test]
    fn the_models_match_their_reference_outputs() {
        assert!(
            root().join("models/cw-v1-s-v7/model.json").is_file(),
            "models/cw-v1-s-v7 is missing"
        );
        let mut dirs = vec![
            "testdata/model-tiny",
            "models/cw-v1-s-v7",
            "models/cw-v1-s-v6",
        ];
        // the models of earlier versions exist only in the private repository: checked when present
        for old in ["cw-v1-s", "cw-v1-s-v3", "cw-v1-s-v4", "cw-v1-s-v5"] {
            if root().join("models").join(old).is_dir() {
                dirs.push(old);
            } else {
                eprintln!("skipped (not present): models/{old}");
            }
        }
        for dir in dirs {
            let d = if dir.starts_with("cw-") {
                root().join("models").join(dir)
            } else {
                root().join(dir)
            };
            let meta = std::fs::read_to_string(d.join("model.json")).unwrap();
            let onnx = std::fs::read(d.join("model-stream.onnx")).unwrap();
            let feats = f32s(&d.join("parity_feats.f32"));
            let logits = f32s(&d.join("parity_logits.f32"));
            let key = f32s(&d.join("parity_key.f32"));
            let diff = model_parity(&meta, &onnx, &feats, &logits, &key).unwrap();
            assert!(diff <= 1e-4, "{dir}: {diff}");
            // a damaged reference is seen
            let mut bad = logits.clone();
            bad[5] += 1.0;
            let diff = model_parity(&meta, &onnx, &feats, &bad, &key).unwrap();
            assert!(diff > 0.5, "{dir}: {diff}");
            assert!(model_parity(&meta, &onnx[..100], &feats, &logits, &key).is_err());
        }
    }
}
