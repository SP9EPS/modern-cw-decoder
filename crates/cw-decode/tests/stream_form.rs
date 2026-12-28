//! The streaming form of the model (`model-stream.onnx`, T21.26, SPEC §10) computes the same
//! function as the windowed form: same output frames, same indices, at the same `push` calls.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cw_core::consts::N_FEAT;
use cw_core::decoder::FeatFrame;
use cw_core::rng::Rng;
use cw_decode::{DecodeError, Model, ModelStream, OutFrame, STREAM_FILE};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Tolerance of the task: absolute, on logits and key-mask logits.
const TOL: f32 = 1e-5;

fn repo(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

fn tiny() -> PathBuf {
    repo("testdata/model-tiny")
}

fn parity_frames(dir: &Path) -> Vec<FeatFrame> {
    let b = std::fs::read(dir.join("parity_feats.f32")).unwrap();
    let v: Vec<f32> = b
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect();
    v.as_chunks::<N_FEAT>().0.to_vec()
}

/// Random frames in the value range of real features (as the exporter's parity data).
fn random_frames(seed: u64, n: usize) -> Vec<FeatFrame> {
    let mut rng = Rng::from_seed(seed);
    (0..n)
        .map(|_| {
            let mut f = [0.0f32; N_FEAT];
            for v in f.iter_mut() {
                *v = (rng.normal() as f32).clamp(-0.75, 3.0);
            }
            f
        })
        .collect()
}

/// One output frame with the number of the `push` call that produced it.
type Row = (usize, u64, Vec<f32>, Vec<f32>);

/// Pushes all frames; `reset_at` lists push numbers before which the GRU state is zeroed.
fn run(s: &mut ModelStream, frames: &[FeatFrame], reset_at: &[usize]) -> Vec<Row> {
    let mut out = Vec::new();
    for (n, f) in frames.iter().enumerate() {
        if reset_at.contains(&n) {
            s.reset_state();
        }
        s.push(f, &mut |o: OutFrame| {
            out.push((n, o.index, o.logits.to_vec(), o.key.to_vec()));
        })
        .unwrap();
    }
    out
}

/// Checks push numbers and indices exactly and returns the largest output difference.
fn compare(windowed: &[Row], streaming: &[Row]) -> f32 {
    assert_eq!(windowed.len(), streaming.len());
    let mut max = 0.0f32;
    for (j, (w, s)) in windowed.iter().zip(streaming).enumerate() {
        assert_eq!((w.0, w.1), (s.0, s.1), "push number and index of frame {j}");
        assert_eq!(w.1, j as u64);
        for (a, b) in w.2.iter().zip(&s.2).chain(w.3.iter().zip(&s.3)) {
            let d = (a - b).abs();
            assert!(d.is_finite());
            max = max.max(d);
        }
    }
    max
}

fn both(model: &Arc<Model>) -> (ModelStream, ModelStream) {
    assert!(model.has_stream());
    let (w, s) = (
        ModelStream::new_windowed(Arc::clone(model)),
        ModelStream::new(Arc::clone(model)),
    );
    assert!(!w.is_streaming() && s.is_streaming());
    (w, s)
}

#[test]
fn tiny_model_agrees_on_a_long_random_stream() {
    let model = Arc::new(Model::load(&tiny()).unwrap());
    let frames = random_frames(2126, 121 + 16 * 1500 + 5);
    let (mut w, mut s) = both(&model);
    let (a, b) = (run(&mut w, &frames, &[]), run(&mut s, &frames, &[]));
    assert_eq!(a.len(), 4 * 1501);
    assert_eq!(w.calls(), s.calls());
    let max = compare(&a, &b);
    eprintln!("tiny, 24126 random frames: max abs diff {max:e}");
    assert!(max <= TOL, "max abs diff {max}");
}

#[test]
fn every_shipped_model_agrees_on_parity_features_and_random_frames() {
    let v6 = repo("models/cw-v1-s-v6");
    assert!(
        v6.join(STREAM_FILE).is_file(),
        "{} is missing: run `python3 tools/models/unpack.py`",
        v6.display()
    );
    let mut dirs = vec![tiny(), v6];
    // the models of earlier versions exist only in the private repository: checked when present
    for name in ["cw-v1-s", "cw-v1-s-v3", "cw-v1-s-v4", "cw-v1-s-v5"] {
        let dir = repo("models").join(name);
        if dir.is_dir() {
            dirs.push(dir);
        } else {
            eprintln!("skipped (not present): {}", dir.display());
        }
    }
    for dir in dirs {
        assert!(dir.join(STREAM_FILE).is_file(), "{}", dir.display());
        let model = Arc::new(Model::load(&dir).unwrap());
        let mut frames = parity_frames(&dir);
        assert_eq!(frames.len(), 425);
        let (mut w, mut s) = both(&model);
        let parity = compare(&run(&mut w, &frames, &[]), &run(&mut s, &frames, &[]));
        // a longer stream: the parity frames, then random ones (2041 frames, 484 output frames)
        frames.extend(random_frames(7, 16 * 101));
        let (mut w, mut s) = both(&model);
        let (a, b) = (run(&mut w, &frames, &[]), run(&mut s, &frames, &[]));
        assert_eq!(a.len(), 4 * ((frames.len() - 121) / 16 + 1));
        let long = compare(&a, &b);
        eprintln!(
            "{}: max abs diff {parity:e} (parity features), {long:e} ({} frames)",
            model.meta().name,
            frames.len()
        );
        assert!(parity <= TOL && long <= TOL, "{}", dir.display());
    }
}

#[test]
fn outputs_appear_at_the_same_push_calls_for_any_length() {
    let model = Arc::new(Model::load(&tiny()).unwrap());
    let all = parity_frames(&tiny());
    for n in [0usize, 1, 8, 9, 120, 121, 122, 136, 137, 138, 200, 425] {
        let (mut w, mut s) = both(&model);
        let (a, b) = (run(&mut w, &all[..n], &[]), run(&mut s, &all[..n], &[]));
        let want = if n < 121 { 0 } else { 4 * ((n - 121) / 16 + 1) };
        assert_eq!((a.len(), b.len()), (want, want), "n = {n}");
        assert!(compare(&a, &b) <= TOL);
        // the first output comes with frame 120, then every 16 frames
        for (j, row) in b.iter().enumerate() {
            assert_eq!(row.0, 120 + 16 * (j / 4));
        }
    }
}

#[test]
fn reset_state_keeps_both_forms_equal() {
    let model = Arc::new(Model::load(&tiny()).unwrap());
    let frames = parity_frames(&tiny());
    // resets before any output, while the first window fills, at and between call boundaries
    let resets = [0usize, 50, 121, 137, 200, 201, 333];
    let (mut w, mut s) = both(&model);
    let (a, b) = (run(&mut w, &frames, &resets), run(&mut s, &frames, &resets));
    assert_eq!(a.len(), 80);
    let max = compare(&a, &b);
    eprintln!("tiny, with resets: max abs diff {max:e}");
    assert!(max <= TOL, "max abs diff {max}");
    // the resets do change the result, and only from the first call after frame 121 on
    let (_, mut plain) = both(&model);
    let c = run(&mut plain, &frames, &[]);
    let first = (0..80).find(|&j| b[j].2 != c[j].2).unwrap();
    assert_eq!(
        first, 4,
        "the reset before push 121 changes the second call"
    );
}

#[test]
fn a_directory_without_the_streaming_file_works_as_before() {
    let dir = cw_testkit::temp_dir().join(format!("cw-stream-none-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["model.json", "model.onnx"] {
        std::fs::copy(tiny().join(f), dir.join(f)).unwrap();
    }
    let old = Arc::new(Model::load(&dir).unwrap());
    std::fs::remove_dir_all(&dir).ok();
    assert!(!old.has_stream());
    assert!(old.zero_stream_cache().is_empty());
    let mut st = old.zero_state();
    assert!(matches!(
        old.run_stream(&[0.0; 16 * N_FEAT], &mut st, &mut []),
        Err(DecodeError::Backend(_))
    ));
    let mut s = ModelStream::new(Arc::clone(&old));
    assert!(!s.is_streaming());
    let frames = parity_frames(&tiny());
    let a = run(&mut s, &frames, &[]);
    let with = Arc::new(Model::load(&tiny()).unwrap());
    let mut w = ModelStream::new_windowed(with);
    let b = run(&mut w, &frames, &[]);
    // the same graph on the same path: bit for bit
    assert_eq!(a, b);
}

#[test]
fn from_bytes_has_no_streaming_form_and_with_stream_has_one() {
    let meta = std::fs::read_to_string(tiny().join("model.json")).unwrap();
    let onnx = std::fs::read(tiny().join("model.onnx")).unwrap();
    let stream = std::fs::read(tiny().join(STREAM_FILE)).unwrap();
    assert!(!Model::from_bytes(&meta, &onnx).unwrap().has_stream());
    let m = Model::from_bytes_with_stream(&meta, &onnx, &stream).unwrap();
    assert!(m.has_stream());
    assert_eq!(
        (
            m.stream_frames(),
            m.stream_prime_pad(),
            m.stream_prime_calls()
        ),
        (16, 7, 7)
    );
    // conv1 23*3, conv2 16*3, four blocks 32*6
    assert_eq!(m.zero_stream_cache().len(), 23 * 3 + 16 * 3 + 4 * 32 * 6);
    let (mut st, mut cache) = (m.zero_state(), m.zero_stream_cache());
    assert!(matches!(
        m.run_stream(&[0.0; 5], &mut st, &mut cache),
        Err(DecodeError::BadLength { what: "feats", .. })
    ));
    assert!(matches!(
        m.run_stream(&[0.0; 16 * N_FEAT], &mut st, &mut cache[1..]),
        Err(DecodeError::BadLength { what: "cache", .. })
    ));
    let out = m
        .run_stream(&[0.0; 16 * N_FEAT], &mut st, &mut cache)
        .unwrap();
    assert_eq!((out.logits.len(), out.key.len()), (4 * 49, 16));
    assert!(st.iter().any(|v| *v != 0.0) && cache.iter().any(|v| *v != 0.0));
}

#[test]
fn a_streaming_file_of_another_model_is_refused() {
    let meta = std::fs::read_to_string(tiny().join("model.json")).unwrap();
    let onnx = std::fs::read(tiny().join("model.onnx")).unwrap();
    // other sizes: refused by the shape check
    let v6 = std::fs::read(repo("models/cw-v1-s-v6").join(STREAM_FILE)).unwrap();
    let e = Model::from_bytes_with_stream(&meta, &onnx, &v6)
        .err()
        .unwrap();
    assert!(e.to_string().contains("unexpected shape"), "{e}");
    // the windowed graph in place of the streaming one
    let e = Model::from_bytes_with_stream(&meta, &onnx, &onnx)
        .err()
        .unwrap();
    assert!(e.to_string().contains("number of inputs"), "{e}");
    // garbage
    assert!(Model::from_bytes_with_stream(&meta, &onnx, b"not onnx").is_err());
    assert!(Model::from_bytes_with_stream(&meta, &onnx, &v6[..v6.len() / 2]).is_err());
    // same sizes, other weights: refused by the comparison at load
    let dir = cw_testkit::temp_dir().join(format!("cw-stream-mix-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        repo("models/cw-v1-s-v6").join("model.json"),
        dir.join("model.json"),
    )
    .unwrap();
    // the windowed graph of the same model with a stretch of weights damaged in the middle of the
    // file (the sizes stay those of the streaming file; flipped sign bits, whatever the alignment)
    let mut windowed = std::fs::read(repo("models/cw-v1-s-v6").join("model.onnx")).unwrap();
    let mid = windowed.len() / 2;
    for b in &mut windowed[mid..mid + 4096] {
        *b ^= 0x80;
    }
    std::fs::write(dir.join("model.onnx"), &windowed).unwrap();
    std::fs::copy(
        repo("models/cw-v1-s-v6").join(STREAM_FILE),
        dir.join(STREAM_FILE),
    )
    .unwrap();
    let e = Model::load(&dir).err();
    std::fs::remove_dir_all(&dir).ok();
    let e = e.unwrap();
    assert!(e.to_string().contains("does not match model.onnx"), "{e}");
}

/// Model loaded from the streaming file alone (T21.29, the web page's way).
fn stream_only(dir: &Path) -> Arc<Model> {
    let meta = std::fs::read_to_string(dir.join("model.json")).unwrap();
    let stream = std::fs::read(dir.join(STREAM_FILE)).unwrap();
    Arc::new(Model::from_stream_bytes(&meta, &stream).unwrap())
}

#[test]
fn a_stream_only_model_is_bit_identical_to_the_loaded_model() {
    let mut dirs = vec![tiny()];
    dirs.push(repo("models/cw-v1-s-v6"));
    for dir in dirs {
        let full = Arc::new(Model::load(&dir).unwrap());
        let only = stream_only(&dir);
        assert!(only.has_stream() && !only.has_windowed() && full.has_windowed());
        assert_eq!(only.meta().name, full.meta().name);
        let mut frames = parity_frames(&dir);
        frames.extend(random_frames(11, 16 * 101));
        let a = run(&mut ModelStream::new(full), &frames, &[3, 700]);
        let mut s = ModelStream::new(only);
        assert!(s.is_streaming());
        let b = run(&mut s, &frames, &[3, 700]);
        assert_eq!(a.len(), b.len());
        assert!(!a.is_empty());
        for (x, y) in a.iter().zip(&b) {
            assert_eq!((x.0, x.1), (y.0, y.1));
            // bit for bit
            assert!(x
                .2
                .iter()
                .zip(&y.2)
                .all(|(p, q)| p.to_bits() == q.to_bits()));
            assert!(x
                .3
                .iter()
                .zip(&y.3)
                .all(|(p, q)| p.to_bits() == q.to_bits()));
        }
    }
}

#[test]
fn a_stream_only_model_refuses_the_windowed_calls_with_an_error() {
    let m = stream_only(&tiny());
    let w = m.window() * N_FEAT;
    assert!(matches!(
        m.run(&vec![0.0; w], &mut m.zero_state()),
        Err(DecodeError::Backend(_))
    ));
    let mut s = ModelStream::new_windowed(m);
    let mut res = Ok(());
    for f in random_frames(1, 130) {
        res = res.and(s.push(&f, &mut |_| {}));
    }
    assert!(matches!(res, Err(DecodeError::Backend(_))));
}

#[test]
fn a_bad_stream_only_input_is_an_error() {
    let meta = std::fs::read_to_string(tiny().join("model.json")).unwrap();
    let windowed = std::fs::read(tiny().join("model.onnx")).unwrap();
    let stream = std::fs::read(tiny().join(STREAM_FILE)).unwrap();
    // the windowed graph is not a streaming graph
    assert!(Model::from_stream_bytes(&meta, &windowed).is_err());
    assert!(Model::from_stream_bytes(&meta, &stream[..100]).is_err());
    assert!(Model::from_stream_bytes("{", &stream).is_err());
}
