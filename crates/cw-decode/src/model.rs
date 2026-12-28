//! Model loading and single-call inference (T5.1).

use crate::error::DecodeError;
use crate::vecstate::clear_vector_state;
use cw_core::consts::{FEATURE_VERSION, MODEL_CHUNK, MODEL_RF, MODEL_STRIDE, N_FEAT, VOCAB};
use cw_core::limits::{read_file_capped, read_text_capped, MAX_MODEL_FILE_BYTES};
use serde::Deserialize;
use std::path::Path;
use std::sync::Arc;
use tract_onnx::prelude::*;

/// Largest `model.json` read: 1 MiB (the real file has about 300 bytes).
pub const MAX_META_BYTES: u64 = 1 << 20;

/// Most GRU layers a model may declare (the models in use have 2). A proposal awaiting
/// confirmation: it keeps a damaged `model.json` from sizing the
/// state vector without bound.
pub const MAX_GRU_LAYERS: usize = 16;

/// Most GRU units per layer a model may declare (the models in use have 128–256). A proposal
/// awaiting the confirmation.
pub const MAX_GRU_HIDDEN: usize = 4096;

/// File name of the optional streaming form of the model, next to `model.onnx` (T21.26, SPEC §10).
pub const STREAM_FILE: &str = "model-stream.onnx";

/// Environment variable that makes [`Model::load`] skip `model-stream.onnx`, so every decoder
/// uses the windowed form (for comparisons; any value other than empty or `0`).
pub const WINDOWED_ENV: &str = "CW_MODEL_WINDOWED";

/// Most cache tensors a streaming graph may declare (the models in use have 6).
pub const MAX_STREAM_CACHES: usize = 32;

/// Most values in all cache tensors of a streaming graph (the models in use have about 3700).
pub const MAX_STREAM_CACHE_VALUES: usize = 1 << 20;

/// Largest difference between the two forms accepted by the check at load. Matching graphs
/// differ by rounding only (below 1e-5); a streaming file exported from other weights is far off.
const STREAM_CHECK_TOLERANCE: f32 = 1e-3;

fn default_temperature() -> f32 {
    1.0
}

/// Contents of `model.json` (SPEC §10).
#[derive(Clone, Debug, Deserialize)]
pub struct ModelMeta {
    /// Model name.
    pub name: String,
    /// Feature layout version.
    pub feature_version: u32,
    /// Features per frame.
    pub n_feat: usize,
    /// Vocabulary size.
    pub vocab: usize,
    /// Receptive field in feature frames.
    pub rf: usize,
    /// Time stride.
    pub stride: usize,
    /// Output frames per call.
    pub chunk: usize,
    /// GRU layers.
    pub gru_layers: usize,
    /// GRU units per layer.
    pub gru_hidden: usize,
    /// Training steps (informational).
    #[serde(default)]
    pub trained_steps: u64,
    /// Commit of the exporter (informational).
    #[serde(default)]
    pub git_commit: String,
    /// Free-form notes.
    #[serde(default)]
    pub notes: String,
    /// Temperature that calibrates the confidence of decoded characters (`cwtrain.calibrate`);
    /// 1.0 when the field is missing.
    #[serde(default = "default_temperature")]
    pub conf_temperature: f32,
    /// PyTorch version used for the export (informational, T7/Q7).
    #[serde(default)]
    pub torch_version: String,
    /// ONNX opset of the export (informational, T7/Q7).
    #[serde(default)]
    pub onnx_opset: u32,
}

/// Output of one model call.
pub struct ChunkOutput {
    /// `chunk * vocab` logits, row-major.
    pub logits: Vec<f32>,
    /// `chunk * 4` key-mask logits.
    pub key: Vec<f32>,
}

/// The streaming form: the plan and the shapes of its cache tensors, in input order.
struct StreamPlan {
    plan: Arc<TypedRunnableModel>,
    caches: Vec<[usize; 3]>,
    cache_len: usize,
}

/// A loaded model; share it between channels with `Arc<Model>`.
pub struct Model {
    meta: ModelMeta,
    /// The windowed form (`model.onnx`); `None` for a model loaded from the streaming file alone.
    plan: Option<Arc<TypedRunnableModel>>,
    stream: Option<StreamPlan>,
}

/// True when `CW_MODEL_WINDOWED` asks for the windowed form only.
fn windowed_forced() -> bool {
    windowed_value(std::env::var_os(WINDOWED_ENV).as_deref())
}

/// The meaning of a `CW_MODEL_WINDOWED` value: set, not empty and not `0`.
fn windowed_value(v: Option<&std::ffi::OsStr>) -> bool {
    v.is_some_and(|v| !v.is_empty() && v != "0")
}

fn backend<E: std::fmt::Display>(e: E) -> DecodeError {
    DecodeError::Backend(e.to_string())
}

fn check(field: &'static str, expected: u64, found: u64) -> Result<(), DecodeError> {
    if expected == found {
        Ok(())
    } else {
        Err(DecodeError::Incompatible {
            field,
            expected,
            found,
        })
    }
}

/// Parses `model.json` text and checks it against the constants compiled into the program.
fn parse_meta(text: &str) -> Result<ModelMeta, DecodeError> {
    let meta: ModelMeta =
        serde_json::from_str(text).map_err(|e| DecodeError::Json(e.to_string()))?;
    // a broken calibration must not pass silently as "no calibration"
    if !(meta.conf_temperature.is_finite() && meta.conf_temperature > 0.0) {
        return Err(DecodeError::Json(format!(
            "conf_temperature must be finite and positive, got {}",
            meta.conf_temperature
        )));
    }
    check(
        "feature_version",
        u64::from(FEATURE_VERSION),
        u64::from(meta.feature_version),
    )?;
    for (field, v, max) in [
        ("gru_layers", meta.gru_layers, MAX_GRU_LAYERS),
        ("gru_hidden", meta.gru_hidden, MAX_GRU_HIDDEN),
    ] {
        if v == 0 || v > max {
            return Err(DecodeError::Json(format!(
                "{field} must be 1..={max}, got {v}"
            )));
        }
    }
    check("n_feat", N_FEAT as u64, meta.n_feat as u64)?;
    check("vocab", VOCAB as u64, meta.vocab as u64)?;
    check("rf", MODEL_RF as u64, meta.rf as u64)?;
    check("stride", MODEL_STRIDE as u64, meta.stride as u64)?;
    check("chunk", MODEL_CHUNK as u64, meta.chunk as u64)?;
    Ok(meta)
}

impl Model {
    /// Loads `dir/model.json` and `dir/model.onnx`. Validates meta against cw_core consts.
    pub fn load(dir: &Path) -> Result<Self, DecodeError> {
        let json_path = dir.join("model.json");
        let text = read_text_capped(&json_path, MAX_META_BYTES).map_err(|e| DecodeError::Io {
            path: json_path.display().to_string(),
            message: e.to_string(),
        })?;
        // meta is validated before the weights are read, so a bad meta is reported first
        let meta = parse_meta(&text)?;
        let onnx_path = dir.join("model.onnx");
        if !onnx_path.is_file() {
            return Err(DecodeError::Io {
                path: onnx_path.display().to_string(),
                message: "file not found".to_string(),
            });
        }
        let onnx =
            read_file_capped(&onnx_path, MAX_MODEL_FILE_BYTES).map_err(|e| DecodeError::Io {
                path: onnx_path.display().to_string(),
                message: e.to_string(),
            })?;
        let mut model = Self::build(meta, &onnx)?;
        let stream_path = dir.join(STREAM_FILE);
        if stream_path.is_file() && !windowed_forced() {
            let bytes = read_file_capped(&stream_path, MAX_MODEL_FILE_BYTES).map_err(|e| {
                DecodeError::Io {
                    path: stream_path.display().to_string(),
                    message: e.to_string(),
                }
            })?;
            model.attach_stream(&bytes)?;
        }
        Ok(model)
    }

    /// As [`Model::from_bytes`], plus the bytes of `model-stream.onnx`: the model then also has
    /// the streaming form (T21.26). The streaming graph is checked against the windowed one.
    pub fn from_bytes_with_stream(
        meta_json: &str,
        onnx: &[u8],
        stream_onnx: &[u8],
    ) -> Result<Self, DecodeError> {
        if stream_onnx.len() as u64 > MAX_MODEL_FILE_BYTES {
            return Err(DecodeError::Json("model data over the size limit".into()));
        }
        let mut model = Self::from_bytes(meta_json, onnx)?;
        model.attach_stream(stream_onnx)?;
        Ok(model)
    }

    /// Builds a model from the text of `model.json` and the bytes of `model.onnx`, without
    /// touching the file system (web build, T13.3). Validates meta against cw_core consts
    /// exactly as [`Model::load`] does.
    pub fn from_bytes(meta_json: &str, onnx: &[u8]) -> Result<Self, DecodeError> {
        if meta_json.len() as u64 > MAX_META_BYTES || onnx.len() as u64 > MAX_MODEL_FILE_BYTES {
            return Err(DecodeError::Json("model data over the size limit".into()));
        }
        let meta = parse_meta(meta_json)?;
        Self::build(meta, onnx)
    }

    fn build(meta: ModelMeta, onnx: &[u8]) -> Result<Self, DecodeError> {
        let window = meta.rf + meta.stride * (meta.chunk - 1);
        let mut reader = onnx;
        let plan = tract_onnx::onnx()
            .model_for_read(&mut reader)
            .map_err(backend)?
            .with_input_fact(0, f32::fact([1, window, meta.n_feat]).into())
            .map_err(backend)?
            .with_input_fact(1, f32::fact([meta.gru_layers, 1, meta.gru_hidden]).into())
            .map_err(backend)?
            .into_optimized()
            .map_err(backend)?
            .into_runnable()
            .map_err(backend)?;
        Ok(Model {
            meta,
            plan: Some(plan),
            stream: None,
        })
    }

    /// Builds a model from the text of `model.json` and the bytes of `model-stream.onnx` alone,
    /// without the windowed form and without touching the file system (web build, T21.29). The
    /// streaming graph is validated against `model.json` as in [`Model::load`]; the comparison
    /// with the windowed graph is not made (there is none: the tests check the equivalence).
    /// Such a model supports [`Model::run_stream`] and so [`crate::ModelStream::new`]; the
    /// windowed calls ([`Model::run`], [`crate::ModelStream::new_windowed`]) return an error.
    pub fn from_stream_bytes(meta_json: &str, stream_onnx: &[u8]) -> Result<Self, DecodeError> {
        if meta_json.len() as u64 > MAX_META_BYTES
            || stream_onnx.len() as u64 > MAX_MODEL_FILE_BYTES
        {
            return Err(DecodeError::Json("model data over the size limit".into()));
        }
        let meta = parse_meta(meta_json)?;
        let mut model = Model {
            meta,
            plan: None,
            stream: None,
        };
        model.attach_stream(stream_onnx)?;
        Ok(model)
    }

    /// True when the model has the windowed form (`model.onnx`).
    pub fn has_windowed(&self) -> bool {
        self.plan.is_some()
    }

    /// Loads the streaming graph, validates its inputs and outputs against `model.json` and
    /// checks on one window that it computes the same function as the windowed graph.
    fn attach_stream(&mut self, onnx: &[u8]) -> Result<(), DecodeError> {
        let bad = |what: &str| DecodeError::Backend(format!("{STREAM_FILE}: {what}"));
        let mut reader = onnx;
        let typed = tract_onnx::onnx()
            .model_for_read(&mut reader)
            .map_err(backend)?
            .into_optimized()
            .map_err(backend)?;
        let shape = |outlet: bool, ix: usize| -> Result<Vec<usize>, DecodeError> {
            let fact = if outlet {
                typed.output_fact(ix)
            } else {
                typed.input_fact(ix)
            }
            .map_err(backend)?;
            if fact.datum_type != f32::datum_type() {
                return Err(bad("a tensor is not f32"));
            }
            fact.shape
                .as_concrete()
                .map(<[usize]>::to_vec)
                .ok_or_else(|| bad("a tensor has no fixed shape"))
        };
        let n_in = typed.inputs.len();
        if !(3..=2 + MAX_STREAM_CACHES).contains(&n_in) || typed.outputs.len() != n_in + 1 {
            return Err(bad("unexpected number of inputs or outputs"));
        }
        let m = &self.meta;
        let h = vec![m.gru_layers, 1, m.gru_hidden];
        if shape(false, 0)? != [1, self.stream_frames(), m.n_feat]
            || shape(false, 1)? != h
            || shape(true, 0)? != [1, m.chunk, m.vocab]
            || shape(true, 1)? != [1, m.chunk, 4]
            || shape(true, 2)? != h
        {
            return Err(bad(
                "feats, h_in, logits, key or h_out has an unexpected shape",
            ));
        }
        let mut caches = Vec::with_capacity(n_in - 2);
        let mut cache_len = 0usize;
        for ix in 2..n_in {
            let s = shape(false, ix)?;
            if s != shape(true, ix + 1)? {
                return Err(bad("a cache changes shape between input and output"));
            }
            let dims: [usize; 3] = s
                .as_slice()
                .try_into()
                .map_err(|_| bad("a cache is not a rank-3 tensor"))?;
            let len = dims
                .iter()
                .try_fold(1usize, |a, d| a.checked_mul(*d))
                .filter(|v| *v > 0)
                .ok_or_else(|| bad("a cache has a bad size"))?;
            cache_len = cache_len.saturating_add(len);
            if cache_len > MAX_STREAM_CACHE_VALUES {
                return Err(bad("the caches are over the size limit"));
            }
            caches.push(dims);
        }
        let plan = typed.into_runnable().map_err(backend)?;
        self.stream = Some(StreamPlan {
            plan,
            caches,
            cache_len,
        });
        if self.plan.is_none() {
            return Ok(());
        }
        let diff = match self.stream_check() {
            Ok(d) => d,
            Err(e) => {
                self.stream = None;
                return Err(e);
            }
        };
        if diff.is_nan() || diff > STREAM_CHECK_TOLERANCE {
            self.stream = None;
            return Err(bad(&format!(
                "does not match model.onnx (difference {diff} on the check window); \
                 export it again with cwtrain.export_stream"
            )));
        }
        Ok(())
    }

    /// Largest difference between the windowed call and the primed streaming calls on one fixed
    /// window with zero GRU state.
    fn stream_check(&self) -> Result<f32, DecodeError> {
        let (w, nf, n) = (self.window(), self.meta.n_feat, self.stream_frames());
        let pad = self.stream_prime_pad();
        let mut feats = vec![0.0f32; (pad + w) * nf];
        for (i, v) in feats[pad * nf..].iter_mut().enumerate() {
            *v = ((i * 37 % 101) as f32) / 50.0 - 1.0;
        }
        let want = self.run(&feats[pad * nf..], &mut self.zero_state())?;
        let mut cache = self.zero_stream_cache();
        let mut got = None;
        for chunk in feats.chunks_exact(n * nf) {
            got = Some(self.run_stream(chunk, &mut self.zero_state(), &mut cache)?);
        }
        let got = got.ok_or(DecodeError::Backend("empty stream check".into()))?;
        Ok(want
            .logits
            .iter()
            .zip(&got.logits)
            .chain(want.key.iter().zip(&got.key))
            .fold(0.0f32, |m, (a, b)| {
                let d = (a - b).abs();
                if d.is_nan() {
                    f32::NAN
                } else {
                    m.max(d)
                }
            }))
    }

    /// True when the model has the streaming form (`model-stream.onnx` was loaded).
    pub fn has_stream(&self) -> bool {
        self.stream.is_some()
    }

    /// Feature frames per streaming call: chunk * stride (= 16), the step of the window.
    pub fn stream_frames(&self) -> usize {
        self.meta.chunk * self.meta.stride
    }

    /// Zero frames that stand before frame 0 in the first streaming call (= 7), so that the
    /// streaming calls end at the same frames as the windowed ones (SPEC §10).
    pub fn stream_prime_pad(&self) -> usize {
        let n = self.stream_frames();
        n - 1 - (self.window() - 1) % n
    }

    /// Streaming calls that only fill the caches before the first call with outputs (= 7).
    pub fn stream_prime_calls(&self) -> usize {
        (self.window() - 1) / self.stream_frames()
    }

    /// Zero caches of the streaming form, all cache tensors in input order; empty without it.
    pub fn zero_stream_cache(&self) -> Vec<f32> {
        vec![0.0; self.stream.as_ref().map_or(0, |s| s.cache_len)]
    }

    /// One call of the streaming form. `feats`: `stream_frames() * n_feat` new values, row-major;
    /// `state` (GRU) and `cache` (from [`Model::zero_stream_cache`]) are updated in place.
    pub fn run_stream(
        &self,
        feats: &[f32],
        state: &mut [f32],
        cache: &mut [f32],
    ) -> Result<ChunkOutput, DecodeError> {
        let Some(stream) = &self.stream else {
            return Err(DecodeError::Backend(
                "the model has no streaming form".into(),
            ));
        };
        let (n, nf) = (self.stream_frames(), self.meta.n_feat);
        let (l, h) = (self.meta.gru_layers, self.meta.gru_hidden);
        for (what, expected, found) in [
            ("feats", n * nf, feats.len()),
            ("state", l * h, state.len()),
            ("cache", stream.cache_len, cache.len()),
        ] {
            if expected != found {
                return Err(DecodeError::BadLength {
                    what,
                    expected,
                    found,
                });
            }
        }
        let tensor = |shape: [usize; 3], v: &[f32]| -> Result<TValue, DecodeError> {
            Ok(Tensor::from_shape(&shape, v).map_err(backend)?.into())
        };
        let mut inputs: TVec<TValue> = tvec!();
        inputs.push(tensor([1, n, nf], feats)?);
        inputs.push(tensor([l, 1, h], state)?);
        let mut at = 0;
        for d in &stream.caches {
            let len = d[0] * d[1] * d[2];
            inputs.push(tensor(*d, &cache[at..at + len])?);
            at += len;
        }
        // a fresh plan state per call, as in `run`: a persistent state of tract 0.23.10 may
        // ignore the initial GRU state after its first call
        let out = stream.plan.run(inputs);
        clear_vector_state();
        let out = out.map_err(backend)?;
        if out.len() != 3 + stream.caches.len() {
            return Err(DecodeError::Backend("unexpected output count".into()));
        }
        let copy = |ix: usize, what: &'static str, dst: &mut [f32]| -> Result<(), DecodeError> {
            let view = out[ix].to_plain_array_view::<f32>().map_err(backend)?;
            if view.len() != dst.len() {
                return Err(DecodeError::BadLength {
                    what,
                    expected: dst.len(),
                    found: view.len(),
                });
            }
            // a contiguous output is copied as a slice: element-wise iteration over the 3700
            // cache values costs about a tenth of the whole call
            match view.as_slice() {
                Some(src) => dst.copy_from_slice(src),
                None => {
                    for (d, v) in dst.iter_mut().zip(view.iter()) {
                        *d = *v;
                    }
                }
            }
            Ok(())
        };
        let mut logits = vec![0.0f32; self.meta.chunk * self.meta.vocab];
        let mut key = vec![0.0f32; self.meta.chunk * 4];
        copy(0, "logits", &mut logits)?;
        copy(1, "key", &mut key)?;
        copy(2, "h_out", state)?;
        let mut at = 0;
        for (i, d) in stream.caches.iter().enumerate() {
            let len = d[0] * d[1] * d[2];
            copy(3 + i, "cache", &mut cache[at..at + len])?;
            at += len;
        }
        Ok(ChunkOutput { logits, key })
    }

    /// The parsed `model.json`.
    pub fn meta(&self) -> &ModelMeta {
        &self.meta
    }

    /// Number of feature frames per call: rf + stride * (chunk - 1)  (= 121).
    pub fn window(&self) -> usize {
        self.meta.rf + self.meta.stride * (self.meta.chunk - 1)
    }

    /// Zero GRU state: gru_layers * gru_hidden values.
    pub fn zero_state(&self) -> Vec<f32> {
        vec![0.0; self.meta.gru_layers * self.meta.gru_hidden]
    }

    /// `feats`: window * n_feat values, row-major. `state` is updated in place.
    pub fn run(&self, feats: &[f32], state: &mut [f32]) -> Result<ChunkOutput, DecodeError> {
        let (w, nf) = (self.window(), self.meta.n_feat);
        if feats.len() != w * nf {
            return Err(DecodeError::BadLength {
                what: "feats",
                expected: w * nf,
                found: feats.len(),
            });
        }
        let (l, h) = (self.meta.gru_layers, self.meta.gru_hidden);
        if state.len() != l * h {
            return Err(DecodeError::BadLength {
                what: "state",
                expected: l * h,
                found: state.len(),
            });
        }
        let Some(plan) = &self.plan else {
            return Err(DecodeError::Backend(
                "the model has no windowed form (it was loaded from model-stream.onnx alone)"
                    .into(),
            ));
        };
        let x =
            tract_ndarray::Array3::from_shape_vec((1, w, nf), feats.to_vec()).map_err(backend)?;
        let s =
            tract_ndarray::Array3::from_shape_vec((l, 1, h), state.to_vec()).map_err(backend)?;
        let out = plan.run(tvec!(Tensor::from(x).into(), Tensor::from(s).into()));
        clear_vector_state();
        let out = out.map_err(backend)?;
        let logits: Vec<f32> = out[0]
            .to_plain_array_view::<f32>()
            .map_err(backend)?
            .iter()
            .copied()
            .collect();
        let key: Vec<f32> = out[1]
            .to_plain_array_view::<f32>()
            .map_err(backend)?
            .iter()
            .copied()
            .collect();
        let h_out = out[2].to_plain_array_view::<f32>().map_err(backend)?;
        if h_out.len() != state.len() {
            return Err(DecodeError::BadLength {
                what: "h_out",
                expected: state.len(),
                found: h_out.len(),
            });
        }
        for (d, v) in state.iter_mut().zip(h_out.iter()) {
            *d = *v;
        }
        Ok(ChunkOutput { logits, key })
    }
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

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn clearing_the_vector_state_changes_no_output() {
        // the call is made inside `run`; made again between two runs it must not change a bit
        let m = Model::load(&tiny()).unwrap();
        let feats: Vec<f32> = (0..121 * 23).map(|i| (i % 17) as f32 * 0.01).collect();
        let (mut sa, mut sb) = (m.zero_state(), m.zero_state());
        let a = m.run(&feats, &mut sa).unwrap();
        clear_vector_state();
        clear_vector_state();
        let b = m.run(&feats, &mut sb).unwrap();
        assert_eq!(a.logits, b.logits);
        assert_eq!(a.key, b.key);
        assert_eq!(sa, sb);
    }

    #[test]
    fn model_is_send_and_sync() {
        assert_send_sync::<Model>();
    }

    #[test]
    fn windowed_env_values() {
        use std::ffi::OsStr;
        assert!(!windowed_value(None));
        assert!(!windowed_value(Some(OsStr::new(""))));
        assert!(!windowed_value(Some(OsStr::new("0"))));
        assert!(windowed_value(Some(OsStr::new("1"))));
        assert!(windowed_value(Some(OsStr::new("yes"))));
    }

    #[test]
    fn tiny_model_has_a_streaming_form_that_passes_the_load_check() {
        let m = Model::load(&tiny()).unwrap();
        assert!(m.has_stream());
        assert_eq!((m.stream_prime_pad(), m.stream_prime_calls()), (7, 7));
        let diff = m.stream_check().unwrap();
        assert!(diff <= 1e-5, "difference {diff}");
    }

    #[test]
    fn loads_tiny_model() {
        let m = Model::load(&tiny()).unwrap();
        assert_eq!(m.window(), 121);
        assert_eq!(
            m.zero_state().len(),
            m.meta().gru_layers * m.meta().gru_hidden
        );
        assert_eq!(m.meta().name, "tiny");
    }

    #[test]
    fn run_on_zeros_gives_finite_output_and_nonzero_state() {
        let m = Model::load(&tiny()).unwrap();
        let mut st = m.zero_state();
        let out = m.run(&vec![0.0; 121 * 23], &mut st).unwrap();
        assert_eq!(out.logits.len(), 4 * 49);
        assert_eq!(out.key.len(), 16);
        assert!(out.logits.iter().chain(&out.key).all(|v| v.is_finite()));
        assert!(st.iter().any(|v| *v != 0.0));
    }

    #[test]
    fn missing_files_and_bad_meta_are_errors() {
        let dir = cw_testkit::temp_dir().join(format!("cw-decode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(matches!(Model::load(&dir), Err(DecodeError::Io { .. })));
        let json = std::fs::read_to_string(tiny().join("model.json")).unwrap();
        let bad = json.replace("\"rf\": 109", "\"rf\": 100");
        assert_ne!(json, bad);
        std::fs::write(dir.join("model.json"), &bad).unwrap();
        match Model::load(&dir) {
            Err(DecodeError::Incompatible {
                field,
                expected,
                found,
            }) => {
                assert_eq!((field, expected, found), ("rf", 109, 100));
            }
            other => panic!("unexpected {:?}", other.err()),
        }
        std::fs::write(dir.join("model.json"), "{ not json").unwrap();
        assert!(matches!(Model::load(&dir), Err(DecodeError::Json(_))));
        // valid json but no onnx file
        std::fs::write(dir.join("model.json"), &json).unwrap();
        assert!(matches!(Model::load(&dir), Err(DecodeError::Io { .. })));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn from_bytes_equals_load_on_tiny() {
        let dir = tiny();
        let a = Model::load(&dir).unwrap();
        let meta = std::fs::read_to_string(dir.join("model.json")).unwrap();
        let onnx = std::fs::read(dir.join("model.onnx")).unwrap();
        let b = Model::from_bytes(&meta, &onnx).unwrap();
        assert_eq!(a.meta().name, b.meta().name);
        assert_eq!(a.window(), b.window());
        let feats: Vec<f32> = (0..121 * 23)
            .map(|i| ((i * 37 % 101) as f32) / 50.0 - 1.0)
            .collect();
        let (mut sa, mut sb) = (a.zero_state(), b.zero_state());
        for _ in 0..3 {
            let oa = a.run(&feats, &mut sa).unwrap();
            let ob = b.run(&feats, &mut sb).unwrap();
            for (x, y) in oa
                .logits
                .iter()
                .zip(&ob.logits)
                .chain(oa.key.iter().zip(&ob.key))
            {
                assert!((x - y).abs() <= 1e-6, "{x} vs {y}");
            }
            for (x, y) in sa.iter().zip(&sb) {
                assert!((x - y).abs() <= 1e-6);
            }
        }
    }

    #[test]
    fn from_bytes_rejects_bad_json_bad_meta_and_garbage_onnx() {
        let dir = tiny();
        let meta = std::fs::read_to_string(dir.join("model.json")).unwrap();
        let onnx = std::fs::read(dir.join("model.onnx")).unwrap();
        assert!(matches!(
            Model::from_bytes("{ not json", &onnx),
            Err(DecodeError::Json(_))
        ));
        let bad = meta.replace("\"rf\": 109", "\"rf\": 100");
        assert_ne!(meta, bad);
        assert!(matches!(
            Model::from_bytes(&bad, &onnx),
            Err(DecodeError::Incompatible { field: "rf", .. })
        ));
        assert!(matches!(
            Model::from_bytes(&meta, b"this is not an onnx file"),
            Err(DecodeError::Backend(_))
        ));
        assert!(matches!(
            Model::from_bytes(&meta, &[]),
            Err(DecodeError::Backend(_))
        ));
        assert!(matches!(
            Model::from_bytes(&meta, &onnx[..onnx.len() / 2]),
            Err(DecodeError::Backend(_))
        ));
    }

    #[test]
    fn wrong_lengths_are_errors() {
        let m = Model::load(&tiny()).unwrap();
        let mut st = m.zero_state();
        assert!(matches!(
            m.run(&[0.0; 10], &mut st),
            Err(DecodeError::BadLength { .. })
        ));
        let mut short = vec![0.0; 3];
        assert!(matches!(
            m.run(&vec![0.0; 121 * 23], &mut short),
            Err(DecodeError::BadLength { .. })
        ));
    }

    #[test]
    fn a_bad_conf_temperature_is_refused_at_load() {
        let src =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/model-tiny");
        let dir = cw_testkit::temp_dir().join(format!("cw-conf-t-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(src.join("model.onnx"), dir.join("model.onnx")).unwrap();
        let meta = std::fs::read_to_string(src.join("model.json")).unwrap();
        let with = |t: &str| meta.replacen('{', &format!("{{\"conf_temperature\": {t},"), 1);
        for bad in ["0.0", "-1.5"] {
            std::fs::write(dir.join("model.json"), with(bad)).unwrap();
            assert!(
                Model::load(&dir).is_err(),
                "conf_temperature {bad} must be refused"
            );
        }
        std::fs::write(dir.join("model.json"), with("1.4")).unwrap();
        let m = Model::load(&dir).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert!((m.meta().conf_temperature - 1.4).abs() < 1e-6);
    }

    #[test]
    fn meta_accepts_missing_and_present_export_fields() {
        let base = r#"{"name":"x","feature_version":1,"n_feat":23,"vocab":49,"rf":109,"stride":4,
                      "chunk":4,"gru_layers":2,"gru_hidden":32"#;
        let old: ModelMeta = serde_json::from_str(&format!("{base}}}")).unwrap();
        assert_eq!((old.torch_version.as_str(), old.onnx_opset), ("", 0));
        assert!(
            (old.conf_temperature - 1.0).abs() < 1e-9,
            "a missing field means 1.0"
        );
        let hot: ModelMeta =
            serde_json::from_str(&format!(r#"{base},"conf_temperature":1.7}}"#)).unwrap();
        assert!((hot.conf_temperature - 1.7).abs() < 1e-6);
        let new: ModelMeta = serde_json::from_str(&format!(
            r#"{base},"torch_version":"2.4.1","onnx_opset":17}}"#
        ))
        .unwrap();
        assert_eq!((new.torch_version.as_str(), new.onnx_opset), ("2.4.1", 17));
    }
}
