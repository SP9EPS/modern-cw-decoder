//! Frame-by-frame streaming on top of `Model` (T5.2, SPEC §10).

use crate::error::DecodeError;
use crate::model::Model;
use cw_core::consts::{MODEL_CHUNK, MODEL_STRIDE, N_FEAT, VOCAB};
use cw_core::decoder::FeatFrame;
use std::sync::Arc;

/// One model output frame.
pub struct OutFrame<'a> {
    /// Output frame index j (0, 1, 2, ...), counted from the start of the stream.
    pub index: u64,
    /// `VOCAB` logits.
    pub logits: &'a [f32],
    /// 4 key-mask logits.
    pub key: &'a [f32],
}

/// State of the streaming form of the model (T21.26).
struct Caches {
    /// Convolution caches, all tensors in input order.
    cache: Vec<f32>,
    /// Calls left that only fill the caches (their outputs are discarded).
    prime_left: usize,
    /// Zero GRU state passed to the priming calls.
    scratch: Vec<f32>,
}

/// Feeds feature frames to a model one at a time: call `q` uses frames
/// `16q ..= 16q + 120` and yields output frames `4q ..= 4q + 3`.
///
/// With the streaming form of the model (`model-stream.onnx`, SPEC §10) each call computes only
/// the 16 new frames; the output frames, their indices and the `push` calls at which they
/// appear are the same as with the windowed form.
pub struct ModelStream {
    model: Arc<Model>,
    state: Vec<f32>,
    /// Pending feature frames: `window * N_FEAT` floats (windowed) or `16 * N_FEAT` (streaming).
    buf: Vec<f32>,
    filled: usize,
    calls: u64,
    /// `Some` on the streaming path.
    caches: Option<Caches>,
}

impl ModelStream {
    /// Create a stream with zero GRU state. Uses the streaming form when the model has one.
    pub fn new(model: Arc<Model>) -> Self {
        if !model.has_stream() {
            return Self::new_windowed(model);
        }
        let state = model.zero_state();
        let caches = Caches {
            cache: model.zero_stream_cache(),
            prime_left: model.stream_prime_calls(),
            scratch: model.zero_state(),
        };
        ModelStream {
            buf: vec![0.0; model.stream_frames() * N_FEAT],
            // frames -7..=-1 are zeros, so the calls end at frames 8, 24, ..., 120, 136, ...
            filled: model.stream_prime_pad(),
            model,
            state,
            calls: 0,
            caches: Some(caches),
        }
    }

    /// Create a stream that uses the windowed form (`model.onnx`) even when the model has the
    /// streaming one: the reference for comparisons.
    pub fn new_windowed(model: Arc<Model>) -> Self {
        let state = model.zero_state();
        let buf = vec![0.0; model.window() * N_FEAT];
        ModelStream {
            model,
            state,
            buf,
            filled: 0,
            calls: 0,
            caches: None,
        }
    }

    /// True when this stream runs the streaming form of the model.
    pub fn is_streaming(&self) -> bool {
        self.caches.is_some()
    }

    /// Push one feature frame. When a chunk completes, calls `on_out` once per output frame.
    pub fn push(
        &mut self,
        frame: &FeatFrame,
        on_out: &mut dyn FnMut(OutFrame),
    ) -> Result<(), DecodeError> {
        self.buf[self.filled * N_FEAT..(self.filled + 1) * N_FEAT].copy_from_slice(frame);
        self.filled += 1;
        let out = if let Some(c) = &mut self.caches {
            if self.filled < self.model.stream_frames() {
                return Ok(());
            }
            self.filled = 0;
            if c.prime_left > 0 {
                // priming: the GRU state stays zero and nothing is emitted
                c.prime_left -= 1;
                c.scratch.iter_mut().for_each(|v| *v = 0.0);
                self.model
                    .run_stream(&self.buf, &mut c.scratch, &mut c.cache)?;
                return Ok(());
            }
            self.model
                .run_stream(&self.buf, &mut self.state, &mut c.cache)?
        } else {
            let window = self.model.window();
            if self.filled < window {
                return Ok(());
            }
            let res = self.model.run(&self.buf, &mut self.state);
            // the window slides by 16 feature frames (4 output frames * stride 4), also after
            // an error (a model without the windowed form), so that the buffer never overflows
            let shift = MODEL_CHUNK * MODEL_STRIDE;
            self.buf.copy_within(shift * N_FEAT..window * N_FEAT, 0);
            self.filled = window - shift;
            res?
        };
        for j in 0..MODEL_CHUNK {
            on_out(OutFrame {
                index: self.calls * MODEL_CHUNK as u64 + j as u64,
                logits: &out.logits[j * VOCAB..(j + 1) * VOCAB],
                key: &out.key[j * 4..(j + 1) * 4],
            });
        }
        self.calls += 1;
        Ok(())
    }

    /// Resets GRU state to zero but keeps frame alignment and numbering (and, on the streaming
    /// path, the convolution caches: they hold the same frames as the window does).
    pub fn reset_state(&mut self) {
        self.state.iter_mut().for_each(|v| *v = 0.0);
    }

    /// Number of model calls that produced output so far.
    pub fn calls(&self) -> u64 {
        self.calls
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tiny_dir() -> PathBuf {
        PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/model-tiny"
        ))
    }

    fn read_f32(name: &str) -> Vec<f32> {
        let b = std::fs::read(tiny_dir().join(name)).unwrap();
        b.as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect()
    }

    fn model() -> Arc<Model> {
        Arc::new(Model::load(&tiny_dir()).unwrap())
    }

    fn frames(n: usize) -> Vec<FeatFrame> {
        let f = read_f32("parity_feats.f32");
        f.as_chunks::<N_FEAT>()
            .0
            .iter()
            .take(n)
            .map(|c| {
                let mut a = [0.0f32; N_FEAT];
                a.copy_from_slice(c);
                a
            })
            .collect()
    }

    fn run_all(s: &mut ModelStream, fr: &[FeatFrame]) -> Vec<(u64, Vec<f32>, Vec<f32>)> {
        let mut out = Vec::new();
        for f in fr {
            s.push(f, &mut |o: OutFrame| {
                out.push((o.index, o.logits.to_vec(), o.key.to_vec()));
            })
            .unwrap();
        }
        out
    }

    /// Both paths of the same model: streaming (the default for this model) and windowed.
    fn streams() -> [ModelStream; 2] {
        let s = [
            ModelStream::new(model()),
            ModelStream::new_windowed(model()),
        ];
        assert!(s[0].is_streaming() && !s[1].is_streaming());
        s
    }

    #[test]
    fn matches_pytorch_parity_data() {
        for s in streams() {
            parity_of(s);
        }
    }

    fn parity_of(mut s: ModelStream) {
        let out = run_all(&mut s, &frames(425));
        assert_eq!(out.len(), 80);
        let (want_l, want_k) = (read_f32("parity_logits.f32"), read_f32("parity_key.f32"));
        let mut max = 0.0f32;
        for (j, (idx, l, k)) in out.iter().enumerate() {
            assert_eq!(*idx, j as u64);
            for (a, b) in l.iter().zip(&want_l[j * VOCAB..]) {
                max = max.max((a - b).abs());
            }
            for (a, b) in k.iter().zip(&want_k[j * 4..]) {
                max = max.max((a - b).abs());
            }
        }
        assert!(max <= 1e-4, "max abs diff {max}");
    }

    #[test]
    fn output_count_formula() {
        let all = frames(425);
        for n in [0usize, 1, 120, 121, 122, 136, 137, 200, 425] {
            for mut s in streams() {
                let got = run_all(&mut s, &all[..n]).len();
                let want = if n < 121 { 0 } else { 4 * ((n - 121) / 16 + 1) };
                assert_eq!(got, want, "n = {n}");
                assert_eq!(s.calls(), want as u64 / 4);
            }
        }
    }

    #[test]
    fn reset_changes_results_but_not_numbering() {
        for [plain, reset] in [
            [ModelStream::new(model()), ModelStream::new(model())],
            [
                ModelStream::new_windowed(model()),
                ModelStream::new_windowed(model()),
            ],
        ] {
            reset_of(plain, reset);
        }
    }

    fn reset_of(mut plain: ModelStream, mut reset: ModelStream) {
        let all = frames(425);
        let a = run_all(&mut plain, &all);
        let mut b = run_all(&mut reset, &all[..200]);
        reset.reset_state();
        b.extend(run_all(&mut reset, &all[200..]));
        assert_eq!(a.len(), b.len());
        for (j, (x, y)) in a.iter().zip(&b).enumerate() {
            assert_eq!(x.0, y.0);
            assert_eq!(y.0, j as u64);
        }
        let first_after: usize = (0..a.len()).find(|&j| a[j].1 != b[j].1).unwrap();
        assert!(first_after >= 8, "frames before the reset must match");
    }

    #[test]
    #[ignore = "performance check, run manually with --release"]
    fn perf_windowed_against_streaming() {
        let dir = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../models/cw-v1-s-v6"
        ));
        let m = Arc::new(Model::load(&dir).unwrap());
        assert!(m.has_stream());
        // varying input, as in real use
        let mut rng = cw_core::rng::Rng::from_seed(1);
        let frames: Vec<FeatFrame> = (0..16 * 3000 + 121)
            .map(|_| {
                let mut f = [0.0f32; N_FEAT];
                f.iter_mut()
                    .for_each(|v| *v = (rng.normal() as f32).clamp(-0.75, 3.0));
                f
            })
            .collect();
        for mut s in [
            ModelStream::new_windowed(Arc::clone(&m)),
            ModelStream::new(Arc::clone(&m)),
        ] {
            let t0 = std::time::Instant::now();
            for f in &frames {
                s.push(f, &mut |_| {}).unwrap();
            }
            eprintln!(
                "streaming {}: mean time per output call {:?}",
                s.is_streaming(),
                t0.elapsed() / s.calls() as u32
            );
        }
    }

    #[test]
    #[ignore = "performance check, run manually with --release"]
    fn perf_10000_calls() {
        let m = model();
        let mut st = m.zero_state();
        let x = vec![0.1f32; m.window() * N_FEAT];
        let t0 = std::time::Instant::now();
        for _ in 0..10_000 {
            m.run(&x, &mut st).unwrap();
        }
        let dt = t0.elapsed();
        eprintln!("mean time per call: {:?}", dt / 10_000);
    }
}
