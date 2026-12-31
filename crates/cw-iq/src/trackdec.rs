//! Decoding of one converted signal with the product's engine: one `Engine` in `Fixed` mode at
//! 600 Hz, AFC with capture mode, the neural decoder; without context unless a [`TrackContext`]
//! is given (T20.3, T38.3).

use crate::error::IqError;
use cw_core::decoder::{chars_to_string, ChannelMemory, DecodedChar, FeatFrame};
use cw_core::token::SPACE;
use cw_decode::second::HeardCalls;
use cw_decode::Model;
use cw_engine::annotation::ANN_LEVEL_FEATURE;
use cw_engine::{
    load_context_parts, scorer_from_parts, second_reader, ContextConfig, DecoderKind, Engine,
    EngineConfig, EngineEvent, EngineParts, Mode,
};
use cw_lang::callposterior::{beam_word_ranks, NbestWords};
use cw_lang::cty::CtyTable;
use cw_lang::{CallBook, NgramModel};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Pitch (Hz) of the audio that [`crate::ddc::Ddc`] produces for the decoder.
pub const TRACK_PITCH_HZ: f64 = 600.0;
/// Width (Hz) of the channel filter of the conversion.
pub const TRACK_WIDTH_HZ: f64 = 700.0;
/// The AFC of a track's decoder may leave the frequency of the track by at most this much, Hz (T70.6). The detector knows the tone
/// to a few hertz; without a limit the capture mode went over to a stronger station up to 60 Hz away.
pub const AFC_RANGE_HZ: f64 = 8.0;
/// How far the AFC of a track's decoder may go from the frequency of the track, Hz; `None` = without a limit, as before T70.6.
/// The default is [`AFC_RANGE_HZ`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AfcRange(pub Option<f64>);

impl Default for AfcRange {
    fn default() -> Self {
        AfcRange(Some(AFC_RANGE_HZ))
    }
}

/// Audio is fed to the engine in pieces of this many samples.
pub const PUSH_CHUNK: usize = 4096;
/// Default model directory (relative to the repository root).
pub const DEFAULT_MODEL_DIR: &str = "models/cw-v1-s-v7";
/// The `target_hz` of the product's `Mode::Single` (the default of `cw-app`, `Settings::default`; a test of `cw-app` keeps the
/// two equal). The tools that measure the product's path (`cw-lab iq product`) take it from here.
pub const PRODUCT_TARGET_HZ: f64 = 600.0;
/// The `capture_hz` of the product's `Mode::Single` (the default of `cw-app`, see [`PRODUCT_TARGET_HZ`]).
pub const PRODUCT_CAPTURE_HZ: f64 = 100.0;

/// Loads a model once; share it between decoders.
pub fn load_model(dir: &Path) -> Result<Arc<Model>, IqError> {
    if !dir.join("model.onnx").exists() {
        return Err(IqError::Decoder(format!(
            "no model in {} (expected model.onnx and model.json); give --model DIR",
            dir.display()
        )));
    }
    Model::load(dir)
        .map(Arc::new)
        .map_err(|e| IqError::Decoder(format!("loading the model from {}: {e}", dir.display())))
}

/// Builds a model from the text of `model.json` and the bytes of `model.onnx` (no file system: the web build, memory,
/// T43.1b); share it between decoders. The same model as [`load_model`] gives from the same files.
pub fn model_from_bytes(meta_json: &str, onnx: &[u8]) -> Result<Arc<Model>, IqError> {
    Model::from_bytes(meta_json, onnx)
        .map(Arc::new)
        .map_err(|e| IqError::Decoder(format!("loading the model from memory: {e}")))
}

/// The context of a decoding of tracks (T38.3): the configuration and the loaded language model,
/// callsign book and country file. Loaded once and shared (`Arc`) by the engines of all tracks,
/// so the result does not depend on how many threads decode.
#[derive(Clone)]
pub struct TrackContext {
    config: ContextConfig,
    parts: EngineParts,
    /// See [`TrackContext::searched_in_place`].
    in_place: bool,
}

impl std::fmt::Debug for TrackContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrackContext")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl TrackContext {
    /// Loads the files named by `config` (language model, callsign book, country file).
    pub fn load(config: ContextConfig) -> Result<Self, IqError> {
        let parts =
            load_context_parts(&config).map_err(|e| IqError::Decoder(format!("context: {e}")))?;
        Ok(TrackContext {
            config,
            parts,
            in_place: false,
        })
    }

    /// Builds the context from a language model, a callsign book and a country file that are already in memory (no file
    /// system, T43.1b); `config` supplies the weights and the profile (its paths are not used). Gives the same context
    /// as [`TrackContext::load`] with files of the same content. The country file is used only when the profile asks for
    /// the zone check. The second opinion, when `config` asks for it, uses the same language model.
    pub fn from_memory(
        config: ContextConfig,
        lm: NgramModel,
        book: Option<CallBook>,
        cty: Option<CtyTable>,
    ) -> Result<Self, IqError> {
        let book = book.map(Arc::new);
        let wrong = |e: cw_engine::EngineError| IqError::Decoder(format!("context: {e}"));
        let second = match &config.second {
            Some(s) => {
                let reader =
                    second_reader(&lm, book.as_deref(), None, s, &config.profile).map_err(wrong)?;
                Some(Arc::new(reader))
            }
            None => None,
        };
        let scorer = scorer_from_parts(&config, lm, book.as_deref()).map_err(wrong)?;
        let parts = EngineParts {
            model: None,
            scorer: Some(scorer),
            book,
            cty: cty.map(Arc::new),
            memory: None,
            second,
            heard: None,
        };
        Ok(TrackContext {
            config,
            parts,
            in_place: false,
        })
    }

    /// The same context for tracks that are decoded side by side, the stretches of time one after another: a callsign that one of them
    /// hears is known to the second opinion about the others ([`ContextConfig::second`]) after [`TrackContext::share_heard`]. In the
    /// context as it is loaded each track knows only its own.
    pub fn side_by_side(&self) -> TrackContext {
        let mut c = self.clone();
        c.parts.heard = Some(HeardCalls::default());
        c
    }

    /// The same context for tracks of a live band (T44.36): the search of a finished transmission runs on the thread that decodes
    /// its track, so the events are the same on every machine and no thread is started beside those of the band.
    pub fn searched_in_place(&self) -> TrackContext {
        let mut c = self.clone();
        c.in_place = true;
        c
    }

    /// What the tracks have heard becomes known to all of them; to be called while none of them is being decoded.
    pub fn share_heard(&self) {
        if let Some(h) = &self.parts.heard {
            h.share();
        }
    }

    /// The configuration the context was loaded with.
    pub fn config(&self) -> &ContextConfig {
        &self.config
    }
}

/// A transmission the context revised, as the engine reports it (engine time, seconds): its
/// greedy text and the text with context. Only those whose text changed are reported, and those with a text of the second opinion
/// also when it is the same (its confidence is not).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackRevision {
    /// Time of the first frame, engine time.
    pub t_start: f64,
    /// Time of the last frame, engine time.
    pub t_end: f64,
    /// The greedy text (as `Revision::raw`).
    pub raw: String,
    /// The text with context (as `Revision::ctx`).
    pub ctx: String,
    /// The tokens of `ctx` (as `Revision::ctx_tokens`), the ones put in place of the characters
    /// of the transmission.
    pub ctx_tokens: Vec<u8>,
    /// The time of each of them, engine time, where it is known (as `Revision::ctx_times`).
    pub ctx_times: Vec<f64>,
    /// Whether it is the text of the second opinion (as `Revision::second`).
    pub second: bool,
}

/// The acoustic n-best list of one transmission of the engine (P2, [`TrackDecoder::keep_nbest`]),
/// engine time.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackNbest {
    /// Time of the first row of the transmission, engine time.
    pub t_start: f64,
    /// Time of the last row, engine time.
    pub t_end: f64,
    /// The callsign-shaped words of the hypotheses.
    pub list: NbestWords,
}

/// One engine on one track.
pub struct TrackDecoder {
    engine: Engine,
    events: Vec<EngineEvent>,
    chars: Vec<(DecodedChar, Option<f32>)>,
    freq: Vec<(f64, f64)>,
    /// The level of every feature frame. Their times are not stored: there are 250 a second for each of hundreds of tracks, and
    /// they follow from `level_runs` (FUNC1.2).
    level: Vec<f32>,
    /// `(index in `level`, time of the opening)`: from this index on the frames are counted from this opening of the channel.
    level_runs: Vec<(usize, f64)>,
    revisions: Vec<TrackRevision>,
    pushed: u64,
    /// Whether the feature frames are kept (`keep_features`, T38.5a); off by default.
    keep_feats: bool,
    feats: Vec<FeatFrame>,
    /// Beam width and hypotheses of the acoustic n-best list (P2); `None` = off.
    nbest: Option<(usize, usize)>,
    nbest_out: Vec<TrackNbest>,
    /// Whether the events of the engine are kept (`keep_events`, T43.4a) and the ones kept since the last `take_kept`.
    keep_ev: bool,
    kept: Vec<EngineEvent>,
    /// Channels the engine opened so far (a `Mode::Single` engine may close the channel and open it again).
    openings: u32,
    /// The channel frequency (audio Hz) at the block in which the first character other than a space came (see
    /// [`TrackDecoder::first_lock_hz`]).
    first_lock: Option<f64>,
}

impl TrackDecoder {
    /// Creates the decoder without context (the model is shared, not loaded again).
    pub fn new(model: Arc<Model>) -> Result<Self, IqError> {
        Self::build(model, None, None)
    }

    /// Creates the decoder with `context`: finished transmissions are revised as the engine does
    /// it (see [`TrackRevision`]).
    pub fn with_context(model: Arc<Model>, context: &TrackContext) -> Result<Self, IqError> {
        Self::build(model, Some(context), None)
    }

    /// Like [`TrackDecoder::with_context`], with the memory of the channel (T38.4, stage 4) the
    /// decoder starts with: the memory the previous track of the same frequency left (see
    /// [`TrackDecoder::take_memory`]), with its end times on this decoder's own time base. The
    /// memory is used only when the context has it on.
    pub fn with_context_memory(
        model: Arc<Model>,
        context: &TrackContext,
        memory: Option<ChannelMemory>,
    ) -> Result<Self, IqError> {
        Self::build(model, Some(context), memory)
    }

    /// The memory the channel left when the decoder was finished (T38.4, stage 4), with its end
    /// times on this decoder's time base (the time of the audio it was given, from its start);
    /// `None` without the memory on. Call it after [`TrackDecoder::finish`].
    pub fn take_memory(&mut self) -> Option<ChannelMemory> {
        self.engine.take_context_memory()
    }

    /// Like [`TrackDecoder::with_context_memory`] (or without a context when `context` is `None`), with the engine in `mode` and
    /// the capture mode of the AFC (`Engine::set_afc_capture`) set to `afc_capture`, or, with `None`, not touched (the engine's own
    /// default: on in `Single`, off in `Multi` and `Fixed`). The decoders of the measuring path ([`TrackDecoder::new`] and the
    /// others) are `Mode::Fixed` at [`TRACK_PITCH_HZ`] with the capture mode on; `cw-app` never calls `set_afc_capture`, so a tool
    /// that measures the product's `Single` mode passes `None`.
    pub fn with_mode(
        model: Arc<Model>,
        context: Option<&TrackContext>,
        memory: Option<ChannelMemory>,
        mode: Mode,
        afc_capture: Option<bool>,
    ) -> Result<Self, IqError> {
        Self::build_with(model, context, memory, mode, afc_capture)
    }

    fn build(
        model: Arc<Model>,
        context: Option<&TrackContext>,
        memory: Option<ChannelMemory>,
    ) -> Result<Self, IqError> {
        Self::build_with(
            model,
            context,
            memory,
            Mode::Fixed {
                freq_hz: TRACK_PITCH_HZ,
            },
            Some(true),
        )
    }

    fn build_with(
        model: Arc<Model>,
        context: Option<&TrackContext>,
        memory: Option<ChannelMemory>,
        mode: Mode,
        afc_capture: Option<bool>,
    ) -> Result<Self, IqError> {
        let cfg = EngineConfig {
            rtty: None,
            sample_rate: 8000,
            mode,
            decoder: DecoderKind::Neural {
                model_dir: PathBuf::new(),
            },
            afc: true,
            emit_spectrum: false,
            capture_features: true,
            context: context.map(|c| c.config.clone()),
        };
        let parts = EngineParts {
            model: Some(model),
            memory,
            ..context.map_or_else(EngineParts::default, |c| c.parts.clone())
        };
        let mut engine =
            Engine::with_parts(cfg, parts).map_err(|e| IqError::Decoder(e.to_string()))?;
        if let Some(on) = afc_capture {
            engine.set_afc_capture(on);
        }
        if context.is_some_and(|c| c.in_place) {
            engine.search_here();
        }
        engine.set_afc_range(AfcRange::default().0);
        // a `Fixed` engine reads nothing from its own spectrum and detector, and this decoder never changes the mode or asks
        // for the tracks: without them the output is the same bits for about an eighth less work (T44.25). Refused, and
        // harmless, in `Single`, which needs the detector.
        let _ = engine.stop_track_detection();
        Ok(TrackDecoder {
            engine,
            events: Vec::new(),
            chars: Vec::new(),
            freq: Vec::new(),
            level: Vec::new(),
            level_runs: vec![(0, 0.0)],
            revisions: Vec::new(),
            pushed: 0,
            keep_feats: false,
            feats: Vec::new(),
            nbest: None,
            nbest_out: Vec::new(),
            keep_ev: false,
            kept: Vec::new(),
            openings: 0,
            first_lock: None,
        })
    }

    /// Sets how far the AFC may go ([`AFC_RANGE_HZ`] without a call), before any audio is given. Only a `Mode::Fixed` engine has
    /// this limit.
    pub fn set_afc_range(&mut self, range: AfcRange) {
        self.engine.set_afc_range(range.0);
    }

    /// The station has moved to `hz` (audio): the AFC keeps within its range of this tone from now on. Nothing happens without a range
    /// ([`TrackDecoder::set_afc_range`]): the AFC follows the station by itself then.
    pub fn follow(&mut self, hz: f64) {
        self.engine.move_afc_range(hz);
    }

    /// How many times the engine opened a channel so far (one for a `Mode::Fixed` engine; more when a `Mode::Single` engine lost
    /// the signal and found another).
    pub fn openings(&self) -> u32 {
        self.openings
    }

    /// The frequency (audio Hz) of the channel in the block in which the first character other than a space was decoded, or `None`
    /// while there is none. It tells where the engine was listening when it first read anything: for a `Mode::Fixed` engine it is
    /// the frequency of the mode (plus what the AFC moved), for a `Mode::Single` engine it is the signal the engine locked on, which
    /// is not the one at the target when a stronger signal within the capture range keys first. (The first `ChannelOpened` of a
    /// `Single` engine is at the target before any signal and says nothing; the channel is then closed and opened again at the
    /// signal found.) The value is that of the end of the block (at most [`PUSH_CHUNK`] samples, 0.5 s), the same instant as the
    /// points of [`TrackDecoder::freq_track`].
    pub fn first_lock_hz(&self) -> Option<f64> {
        self.first_lock
    }

    /// Keeps the events of the engine (the openings, the characters, the revisions, the zone warnings and the callsign candidates;
    /// not the spectrum, the feature frames or the status) for [`TrackDecoder::take_kept`], in engine time (T43.4a). Only keeps
    /// data: the characters, the levels and the revisions do not change.
    pub fn keep_events(&mut self) {
        self.keep_ev = true;
    }

    /// The events kept since the last call (empty unless [`TrackDecoder::keep_events`] was called), oldest first.
    pub fn take_kept(&mut self) -> Vec<EngineEvent> {
        std::mem::take(&mut self.kept)
    }

    /// Keeps every FeatV1 frame the channel produces, for [`TrackDecoder::features`] (T38.5a).
    /// Only keeps data: the characters, the levels and the revisions do not change.
    pub fn keep_features(&mut self) {
        self.keep_feats = true;
    }

    /// Searches every finished transmission of the engine for its acoustic n-best list (P2): a CTC
    /// beam of `width` prefixes, `n_best` hypotheses, no language model, no book
    /// ([`beam_word_ranks`]), on the rows the revision search of the context sees. Only a decoder
    /// with a context has those rows (without one the list stays empty). Only adds data: the
    /// characters, the levels and the revisions do not change.
    pub fn keep_nbest(&mut self, width: usize, n_best: usize) {
        self.nbest = Some((width, n_best));
        self.engine.set_keep_rows(true);
    }

    /// The n-best lists of the transmissions finished so far, in engine time, oldest first
    /// (empty unless [`TrackDecoder::keep_nbest`] was called).
    pub fn nbest(&self) -> &[TrackNbest] {
        &self.nbest_out
    }

    /// The FeatV1 frames the channel produced, in order, when [`TrackDecoder::keep_features`]
    /// was called (empty otherwise). Frame `i` is at `open + i · 4 ms` (SPEC §9).
    pub fn features(&self) -> &[FeatFrame] {
        &self.feats
    }

    fn take_events(&mut self) {
        let info = self.engine.channels();
        let wpm = info.first().and_then(|c| c.wpm);
        for e in self.events.drain(..) {
            if self.keep_ev
                && !matches!(
                    e,
                    EngineEvent::Features { .. }
                        | EngineEvent::Spectrum { .. }
                        | EngineEvent::Status { .. }
                )
            {
                self.kept.push(e.clone());
            }
            match e {
                EngineEvent::ChannelOpened { time_s, .. } => {
                    self.level_runs.push((self.level.len(), time_s));
                    self.openings += 1;
                }
                EngineEvent::Char { ch, .. } => {
                    if self.first_lock.is_none() && ch.token != SPACE {
                        self.first_lock = info.first().map(|c| c.freq_hz);
                    }
                    self.chars.push((ch, wpm));
                }
                EngineEvent::Revision {
                    t_start,
                    t_end,
                    raw,
                    ctx,
                    ctx_tokens,
                    ctx_times,
                    second,
                    ..
                } => self.revisions.push(TrackRevision {
                    t_start,
                    t_end,
                    raw,
                    ctx,
                    ctx_tokens,
                    ctx_times,
                    second,
                }),
                EngineEvent::Features { frames, .. } => {
                    for f in &frames {
                        self.level
                            .push(cw_core::consts::FEAT_SCALE * f[ANN_LEVEL_FEATURE]);
                    }
                    if self.keep_feats {
                        self.feats.extend_from_slice(&frames);
                    }
                }
                _ => {}
            }
        }
        if let Some(c) = info.first() {
            self.freq.push((self.engine.stream_time_s(), c.freq_hz));
        }
        if let Some((width, n_best)) = self.nbest {
            for r in self.engine.take_rows() {
                self.nbest_out.push(TrackNbest {
                    t_start: r.t_start,
                    t_end: r.t_end,
                    list: beam_word_ranks(&r.rows, width, n_best),
                });
            }
        }
    }

    /// Feeds 8 kHz audio (in pieces of at most [`PUSH_CHUNK`] samples, so that the frequency
    /// track has a point about every half second).
    pub fn push(&mut self, audio: &[f32]) {
        for chunk in audio.chunks(PUSH_CHUNK) {
            self.engine.push_audio(chunk, &mut self.events);
            self.pushed += chunk.len() as u64;
            self.take_events();
        }
    }

    /// The audio is cut here in the middle of what the station sends (see [`Engine::cut_sound`]).
    pub fn cut_sound(&mut self) {
        self.engine.cut_sound();
    }

    /// Flushes the decoder at the end of the audio: the end of the file, of the selection or of the track. A word that the first two cut is no callsign
    /// ([`Engine::end_here`]); a track ends in silence.
    pub fn finish(&mut self) {
        self.engine.end_here();
        self.engine.finish(&mut self.events);
        self.take_events();
    }

    /// All characters (spaces included) with the speed of the channel when each came.
    pub fn chars(&self) -> &[(DecodedChar, Option<f32>)] {
        &self.chars
    }

    /// `(stream time, channel frequency)` after every block (follows AFC).
    pub fn freq_track(&self) -> &[(f64, f64)] {
        &self.freq
    }

    /// `(frame time, 4 · feature 6)` of every feature frame, in order.
    pub fn level_track(&self) -> impl Iterator<Item = (f64, f32)> + '_ {
        self.level_runs
            .iter()
            .enumerate()
            .flat_map(|(i, &(from, open_s))| {
                let to = self.level_runs.get(i + 1).map_or(self.level.len(), |r| r.0);
                self.level[from..to]
                    .iter()
                    .enumerate()
                    .map(move |(k, &l)| (open_s + cw_core::timing::frame_time(k as u64), l))
            })
    }

    /// The revisions made by the context, in engine time (empty without context).
    pub fn revisions(&self) -> &[TrackRevision] {
        &self.revisions
    }

    /// Seconds of audio fed.
    pub fn duration_s(&self) -> f64 {
        self.pushed as f64 / 8000.0
    }

    /// The decoded text, trimmed.
    pub fn text(&self) -> String {
        let v: Vec<DecodedChar> = self.chars.iter().map(|c| c.0.clone()).collect();
        chars_to_string(&v).trim().to_string()
    }

    /// Number of characters other than spaces.
    pub fn n_chars(&self) -> usize {
        self.chars.iter().filter(|c| c.0.token != SPACE).count()
    }

    /// Mean confidence of the characters other than spaces (0 without any).
    pub fn conf_mean(&self) -> f64 {
        let n = self.n_chars();
        if n == 0 {
            return 0.0;
        }
        self.chars
            .iter()
            .filter(|c| c.0.token != SPACE)
            .map(|c| f64::from(c.0.confidence))
            .sum::<f64>()
            / n as f64
    }

    /// Speed estimate of the channel when the last character came, WPM.
    pub fn last_wpm(&self) -> Option<f64> {
        self.chars.last().and_then(|c| c.1.map(f64::from))
    }

    /// Median speed estimate over the characters, WPM.
    pub fn wpm(&self) -> Option<f64> {
        let mut v: Vec<f64> = self
            .chars
            .iter()
            .filter_map(|c| c.1.map(f64::from))
            .collect();
        if v.is_empty() {
            return None;
        }
        v.sort_by(f64::total_cmp);
        Some(v[v.len() / 2])
    }

    /// Current channel frequency (600 Hz plus what AFC found), Hz.
    pub fn freq_hz(&self) -> f64 {
        self.freq.last().map_or(TRACK_PITCH_HZ, |f| f.1)
    }
}

#[cfg(test)]
pub(crate) mod second_tests {
    use super::*;
    use cw_engine::{ContextProfile, SecondOpinion, SECOND_LM_FILE};
    use cw_sim::iq::{render_iq, IqScene, IqStation};

    pub(crate) fn root(rel: &str) -> PathBuf {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        root.join(rel)
    }

    /// A context with the second opinion that knows two callsigns.
    pub(crate) fn context() -> TrackContext {
        let lm_path = root("models").join(SECOND_LM_FILE);
        let lm = NgramModel::load(&lm_path).unwrap();
        let config = ContextConfig {
            lm_path: lm_path.clone(),
            scp_path: None,
            active_path: None,
            cty_path: None,
            lm_weight: 0.1,
            call_bonus: 4.0,
            profile: ContextProfile::General,
            length_bonus: 0.0,
            beam: cw_engine::DEFAULT_BEAM,
            n_best: cw_engine::DEFAULT_N_BEST,
            lm_mode: false,
            memory: false,
            rolling: false,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
            second: Some(SecondOpinion {
                lm_path,
                at_once: 0,
                talk: false,
                in_parts: false,
                later_sound: false,
                one_station: false,
                foreign: None,
            }),
        };
        let book = CallBook::from_bytes(b"SP9ABC\nDL1XYZ\n");
        TrackContext::from_memory(config, lm, Some(book), None).unwrap()
    }

    /// What the tracks have heard, in words to compare.
    pub(crate) fn heard(c: &TrackContext) -> String {
        format!("{:?}", c.parts.heard)
    }

    /// A station at `offset_hz` that sends a text with a callsign of the book once.
    pub(crate) fn station(sample_rate: u32, offset_hz: f64, duration_s: f64) -> Vec<(f32, f32)> {
        render_iq(&IqScene {
            seed: 3,
            sample_rate,
            duration_s,
            noise_dbfs: -50.0,
            stations: vec![IqStation {
                text: "CQ TEST DE SP9ABC SP9ABC TEST".into(),
                wpm: 24.0,
                offset_hz,
                snr_db: 25.0,
                start_s: 2.0,
                repeat_gap_s: None,
                carrier: false,
            }],
        })
    }

    #[test]
    fn a_track_that_is_cut_keeps_the_text_of_the_network() {
        // the tiny network is sure of nothing, so a whole transmission is read again
        let model = load_model(&root("testdata/model-tiny")).unwrap();
        let x = station(8000, 600.0, 18.0);
        let audio: Vec<f32> = x.iter().map(|f| f.0).collect();
        let again = |cut: bool| {
            let mut d = TrackDecoder::with_context(model.clone(), &context()).unwrap();
            d.push(&audio[..80_000]);
            if cut {
                d.cut_sound();
            }
            d.push(&audio[80_000..]);
            d.finish();
            d.revisions().iter().filter(|r| r.second).count()
        };
        assert!(again(false) > 0);
        assert_eq!(again(true), 0);
    }
}

#[cfg(test)]
mod memory_tests {
    use super::*;
    use cw_core::decoder::ChannelMemory;
    use cw_engine::{ContextConfig, ContextProfile};
    use std::path::PathBuf;

    fn root(rel: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(rel)
    }

    fn context(memory: bool) -> TrackContext {
        TrackContext::load(ContextConfig {
            lm_path: root("models/lm-v1.json"),
            scp_path: None,
            active_path: None,
            cty_path: None,
            lm_weight: 0.1,
            call_bonus: 4.0,
            profile: ContextProfile::General,
            length_bonus: 0.0,
            beam: cw_engine::DEFAULT_BEAM,
            n_best: cw_engine::DEFAULT_N_BEST,
            lm_mode: false,
            memory,
            rolling: false,
            words_path: None,
            abbrev_path: None,
            word_bonus: 0.0,
            word_letter_bonus: 0.0,
            second: None,
        })
        .unwrap()
    }

    fn one_word() -> ChannelMemory {
        ChannelMemory {
            words: vec![(1.0, "SP9ABC".to_string())],
        }
    }

    #[test]
    fn the_memory_comes_in_with_the_decoder_and_goes_out_after_finish() {
        let model = load_model(&root("testdata/model-tiny")).unwrap();
        let mut d =
            TrackDecoder::with_context_memory(model, &context(true), Some(one_word())).unwrap();
        d.push(&vec![0.0f32; 8000]); // one second of silence: no transmission ends
        d.finish();
        let out = d.take_memory().expect("the memory is on");
        assert!(out.words.contains(&(1.0, "SP9ABC".to_string())), "{out:?}");
    }

    #[test]
    fn without_the_memory_a_track_decoder_takes_none_and_ignores_the_memory_given() {
        let model = load_model(&root("testdata/model-tiny")).unwrap();
        let mut d =
            TrackDecoder::with_context_memory(model.clone(), &context(false), Some(one_word()))
                .unwrap();
        d.push(&vec![0.0f32; 8000]);
        d.finish();
        assert_eq!(d.take_memory(), None);
        let mut plain = TrackDecoder::with_context(model.clone(), &context(false)).unwrap();
        plain.finish();
        assert_eq!(plain.take_memory(), None);
        let mut no_context = TrackDecoder::new(model).unwrap();
        no_context.finish();
        assert_eq!(no_context.take_memory(), None);
    }
}

#[cfg(test)]
mod mode_tests {
    use super::*;
    use cw_sim::iq::{render_iq, IqScene, IqStation};

    fn root(rel: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(rel)
    }

    /// 8 kHz audio: the real part of an IQ scene at 8 kHz (a station at `offset_hz` is a tone at that audio frequency).
    pub(crate) fn audio(offset_hz: f64, start_s: f64, duration_s: f64) -> Vec<f32> {
        let scene = IqScene {
            seed: 5,
            sample_rate: 8000,
            duration_s,
            noise_dbfs: -50.0,
            stations: vec![IqStation {
                text: "CQ TEST QQ9QQ QQ9QQ".into(),
                wpm: 22.0,
                offset_hz,
                snr_db: 25.0,
                start_s,
                repeat_gap_s: Some(2.0),
                carrier: false,
            }],
        };
        render_iq(&scene).iter().map(|f| f.0).collect()
    }

    fn run(mut d: TrackDecoder, a: &[f32]) -> TrackDecoder {
        d.push(a);
        d.finish();
        d
    }

    fn single() -> Mode {
        Mode::Single {
            target_hz: PRODUCT_TARGET_HZ,
            capture_hz: PRODUCT_CAPTURE_HZ,
        }
    }

    fn fixed() -> Mode {
        Mode::Fixed {
            freq_hz: TRACK_PITCH_HZ,
        }
    }

    #[test]
    fn with_mode_fixed_and_the_capture_on_is_the_old_constructor() {
        let model = load_model(&root(DEFAULT_MODEL_DIR)).unwrap();
        let a = audio(603.0, 2.0, 16.0);
        let old = run(TrackDecoder::new(model.clone()).unwrap(), &a);
        let new = run(
            TrackDecoder::with_mode(model, None, None, fixed(), Some(true)).unwrap(),
            &a,
        );
        assert!(old.n_chars() > 10, "{:?}", old.text());
        // determinism: the same decoder, bit for bit
        assert_eq!(old.text(), new.text());
        assert_eq!(old.freq_track(), new.freq_track());
        assert!(old.level_track().eq(new.level_track()));
        assert_eq!(old.chars(), new.chars());
        assert_eq!(old.openings(), new.openings());
        assert_eq!(old.first_lock_hz(), new.first_lock_hz());
    }

    #[test]
    fn leaving_the_afc_capture_alone_is_the_engines_default_which_is_on_in_single() {
        let model = load_model(&root(DEFAULT_MODEL_DIR)).unwrap();
        let a = audio(650.0, 2.0, 16.0);
        let none = run(
            TrackDecoder::with_mode(model.clone(), None, None, single(), None).unwrap(),
            &a,
        );
        let on = run(
            TrackDecoder::with_mode(model, None, None, single(), Some(true)).unwrap(),
            &a,
        );
        assert!(none.text().contains("QQ9QQ"), "{:?}", none.text());
        assert_eq!(none.text(), on.text());
        assert_eq!(none.freq_track(), on.freq_track());
    }

    #[test]
    fn a_single_engine_finds_a_signal_off_the_target_and_says_where() {
        let model = load_model(&root(DEFAULT_MODEL_DIR)).unwrap();
        // the signal is 50 Hz above the target: the engine opens its channel at the target, closes it and opens another one at the
        // signal; the first character is read there
        let d = run(
            TrackDecoder::with_mode(model.clone(), None, None, single(), None).unwrap(),
            &audio(650.0, 2.0, 16.0),
        );
        assert_eq!(d.openings(), 2);
        let f = d.first_lock_hz().unwrap();
        assert!((f - 650.0).abs() < 3.0, "{f}");
        // a signal at the target: one opening, the lock at the target
        let d = run(
            TrackDecoder::with_mode(model, None, None, single(), None).unwrap(),
            &audio(600.0, 2.0, 16.0),
        );
        assert_eq!(d.openings(), 1);
        assert!((d.first_lock_hz().unwrap() - 600.0).abs() < 3.0);
    }

    #[test]
    fn a_fixed_engine_opens_once_and_a_decoder_that_read_nothing_has_no_lock() {
        let model = load_model(&root(DEFAULT_MODEL_DIR)).unwrap();
        let mut d =
            TrackDecoder::with_mode(model.clone(), None, None, fixed(), Some(true)).unwrap();
        assert_eq!((d.openings(), d.first_lock_hz()), (0, None));
        d.push(&vec![0.0f32; 8000]);
        d.finish();
        assert_eq!(d.openings(), 1);
        assert_eq!(d.first_lock_hz(), None);
        // a Single engine that never hears a signal keeps its channel at the target
        let mut s = TrackDecoder::with_mode(model, None, None, single(), None).unwrap();
        s.push(&vec![0.0f32; 8000]);
        s.finish();
        assert!(s.openings() <= 1);
        assert_eq!(s.first_lock_hz(), None);
    }

    #[test]
    fn track_transmissions_shifts_the_times_and_takes_the_marks_from_the_file() {
        use crate::decode::{track_transmissions, FileFrame};
        let model = load_model(&root(DEFAULT_MODEL_DIR)).unwrap();
        let d = run(
            TrackDecoder::with_mode(model, None, None, fixed(), Some(true)).unwrap(),
            &audio(600.0, 2.0, 16.0),
        );
        let file = |duration_s: f64, with_context: bool| FileFrame {
            duration_s,
            start_unix: Some(1.0e9),
            center_hz: Some(7.0e6),
            with_context,
        };
        let t0 = track_transmissions(&d, 7, 3000.0, 12.5, 0.0, &file(1000.0, false));
        assert!(!t0.tx.is_empty());
        assert!(t0.nbest.is_empty() && t0.unmatched == 0);
        let text: String = t0
            .tx
            .iter()
            .map(|t| t.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(text.contains("QQ9QQ"), "{text:?}");
        for (i, t) in t0.tx.iter().enumerate() {
            assert_eq!((t.track, t.seq, t.ev.as_str()), (7, i as u32, "tx"));
            assert!((t.bb_hz - 3000.0).abs() < 1e-9 && (t.snr_db - 12.5).abs() < 1e-9);
            assert!((t.unix_start.unwrap() - (1.0e9 + t.t_start)).abs() < 1e-6);
            // the radio frequency: centre + track + (channel frequency - 600)
            assert!(
                (t.rf_hz.unwrap() - (7.0e6 + 3000.0)).abs() < 5.0,
                "{:?}",
                t.rf_hz
            );
            assert!(t.text_raw.is_none() && !t.cut_end);
        }
        // `shift_s` is added to every time
        let t1 = track_transmissions(&d, 7, 3000.0, 12.5, 10.0, &file(1000.0, false));
        assert_eq!(t1.tx.len(), t0.tx.len());
        for (a, b) in t0.tx.iter().zip(&t1.tx) {
            assert_eq!(a.text, b.text);
            assert!((b.t_start - a.t_start - 10.0).abs() < 1e-9);
            assert!((b.t_end - a.t_end - 10.0).abs() < 1e-9);
            assert_eq!(a.chars.len(), b.chars.len());
            for (x, y) in a.chars.iter().zip(&b.chars) {
                assert!((y.t - x.t - 10.0).abs() < 1e-9);
            }
        }
        // the end of the file decides `cut_end`; a decoder with a context gives `text_raw`
        let end = t0.tx.last().unwrap().t_end;
        let short = track_transmissions(&d, 7, 3000.0, 12.5, 0.0, &file(end + 0.1, true));
        assert!(short.tx.last().unwrap().cut_end);
        assert!(short
            .tx
            .iter()
            .all(|t| t.text_raw.as_deref() == Some(t.text.as_str())));
    }

    /// The times of the levels start again at every opening of the channel, also when two openings come with no frame between.
    #[test]
    fn level_times_follow_the_openings() {
        let mut d = TrackDecoder::new(load_model(&root(DEFAULT_MODEL_DIR)).unwrap()).unwrap();
        d.level = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        d.level_runs = vec![(0, 0.0), (2, 7.0), (2, 9.0), (4, 20.0)];
        let t = cw_core::timing::frame_time;
        let want = [
            (t(0), 1.0),
            (t(1), 2.0),
            (9.0 + t(0), 3.0),
            (9.0 + t(1), 4.0),
            (20.0 + t(0), 5.0),
        ];
        assert!(d.level_track().eq(want));
    }
}
