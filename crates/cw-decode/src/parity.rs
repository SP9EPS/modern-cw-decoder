//! Comparison of the Rust inference with the PyTorch outputs stored next to a model (SPEC §10).

use crate::error::DecodeError;
use crate::model::Model;
use crate::stream::{ModelStream, OutFrame};
use cw_core::consts::{N_FEAT, VOCAB};
use cw_core::decoder::FeatFrame;
use std::path::Path;
use std::sync::Arc;

/// Result of a parity check.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParityReport {
    /// Output frames compared.
    pub frames: usize,
    /// Largest absolute difference over logits and key-mask logits.
    pub max_abs_diff: f32,
}

fn read_f32(path: &Path) -> Result<Vec<f32>, DecodeError> {
    let bytes = cw_core::limits::read_file_capped(path, cw_core::limits::MAX_MODEL_FILE_BYTES)
        .map_err(|e| DecodeError::Backend(format!("{}: {e}", path.display())))?;
    if bytes.len() % 4 != 0 {
        return Err(DecodeError::Backend(format!(
            "{}: length is not a multiple of 4",
            path.display()
        )));
    }
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect())
}

/// The larger of two differences; a NaN counts as infinitely large (it must never pass).
fn worst(max: f32, d: f32) -> f32 {
    if d.is_nan() {
        f32::INFINITY
    } else {
        max.max(d)
    }
}

/// Streams `parity_feats.f32` through the model and compares with `parity_logits.f32` and
/// `parity_key.f32` from `dir`. Fails when a file is missing or the frame counts differ.
pub fn parity_check(dir: &Path, model: Arc<Model>) -> Result<ParityReport, DecodeError> {
    let feats = read_f32(&dir.join("parity_feats.f32"))?;
    let want_logits = read_f32(&dir.join("parity_logits.f32"))?;
    let want_key = read_f32(&dir.join("parity_key.f32"))?;
    parity_check_data(model, &feats, &want_logits, &want_key)
}

/// The comparison of [`parity_check`] for data already in memory (the web build): `feats` are the
/// feature frames (`N_FEAT` values each), `want_logits` and `want_key` the reference outputs.
pub fn parity_check_data(
    model: Arc<Model>,
    feats: &[f32],
    want_logits: &[f32],
    want_key: &[f32],
) -> Result<ParityReport, DecodeError> {
    if !feats.len().is_multiple_of(N_FEAT) {
        return Err(DecodeError::Backend(
            "parity_feats.f32 is not a whole number of frames".into(),
        ));
    }
    let mut stream = ModelStream::new(model);
    let mut frames = 0usize;
    let mut max = 0.0f32;
    let mut mismatch: Option<String> = None;
    for c in feats.as_chunks::<N_FEAT>().0 {
        let mut f: FeatFrame = [0.0; N_FEAT];
        f.copy_from_slice(c);
        stream.push(&f, &mut |o: OutFrame| {
            let j = o.index as usize;
            if (j + 1) * VOCAB > want_logits.len() || (j + 1) * 4 > want_key.len() {
                mismatch
                    .get_or_insert_with(|| format!("more output frames than parity data ({j})"));
                return;
            }
            for (a, b) in o.logits.iter().zip(&want_logits[j * VOCAB..]) {
                max = worst(max, (a - b).abs());
            }
            for (a, b) in o.key.iter().zip(&want_key[j * 4..]) {
                max = worst(max, (a - b).abs());
            }
            frames += 1;
        })?;
    }
    if let Some(m) = mismatch {
        return Err(DecodeError::Backend(m));
    }
    if frames * VOCAB != want_logits.len() || frames * 4 != want_key.len() {
        return Err(DecodeError::Backend(format!(
            "parity data holds {} output frames, the model produced {frames}",
            want_logits.len() / VOCAB
        )));
    }
    Ok(ParityReport {
        frames,
        max_abs_diff: max,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tiny() -> PathBuf {
        PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/model-tiny"
        ))
    }

    #[test]
    fn tiny_model_matches_its_parity_data() {
        let model = Arc::new(Model::load(&tiny()).unwrap());
        let r = parity_check(&tiny(), model).unwrap();
        assert_eq!(r.frames, 80);
        assert!(r.max_abs_diff <= 1e-4, "{}", r.max_abs_diff);
    }

    #[test]
    fn the_in_memory_comparison_agrees_with_the_file_one() {
        let model = Arc::new(Model::load(&tiny()).unwrap());
        let read = |f: &str| read_f32(&tiny().join(f)).unwrap();
        let (feats, logits, key) = (
            read("parity_feats.f32"),
            read("parity_logits.f32"),
            read("parity_key.f32"),
        );
        let a = parity_check_data(Arc::clone(&model), &feats, &logits, &key).unwrap();
        let b = parity_check(&tiny(), model).unwrap();
        assert_eq!(a, b);
        assert!(parity_check_data(
            Arc::new(Model::load(&tiny()).unwrap()),
            &feats[..feats.len() - 1],
            &logits,
            &key
        )
        .is_err());
    }

    #[test]
    fn a_nan_is_never_a_match() {
        assert!(worst(0.0, f32::NAN).is_infinite());
        assert!((worst(0.5, 0.25) - 0.5).abs() < 1e-9);
        assert!((worst(0.25, 0.5) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn missing_or_damaged_parity_data_is_an_error() {
        let model = Arc::new(Model::load(&tiny()).unwrap());
        assert!(parity_check(Path::new("no/such"), Arc::clone(&model)).is_err());
        let d = cw_testkit::temp_dir().join(format!("cw-parity-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for f in ["parity_feats.f32", "parity_logits.f32", "parity_key.f32"] {
            std::fs::copy(tiny().join(f), d.join(f)).unwrap();
        }
        // shortened logits: the frame counts no longer agree
        let l = std::fs::read(d.join("parity_logits.f32")).unwrap();
        std::fs::write(d.join("parity_logits.f32"), &l[..l.len() - 4 * VOCAB]).unwrap();
        assert!(parity_check(&d, Arc::clone(&model)).is_err());
        // a changed value is seen as a difference
        std::fs::write(d.join("parity_logits.f32"), &l).unwrap();
        let mut bad = l.clone();
        bad[103] ^= 0x20; // an exponent byte of one value
        std::fs::write(d.join("parity_logits.f32"), &bad).unwrap();
        let r = parity_check(&d, model).unwrap();
        std::fs::remove_dir_all(&d).ok();
        assert!(r.max_abs_diff > 1e-3, "{}", r.max_abs_diff);
    }
}
