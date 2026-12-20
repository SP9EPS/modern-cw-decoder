//! Scenario distributions for training and benchmarks (T1.8).

use crate::fading::Fading;
use crate::keying::{Fist, FistKind, Fuse, Habit, Pause};
use crate::noise::{Carrier, Qrn};
use crate::noise_lib::{NoiseIndex, NoiseSource};
use crate::plain::{
    gen_plain_text, gen_plain_text_from, gen_plain_text_v10_with, short_words, train_plain_words,
    V10_P_SHORT,
};
use crate::rx::{Agc, RxFilter, RxParams};
use crate::scenario::{QrmStation, Scenario, Station};
use crate::textgen::{
    add_correction, gen_text_for_duration, gen_text_for_duration_v10, gen_text_for_duration_v6,
    keyed_duration_s, nominal_duration_s, punctuate,
};
use crate::tx::TxParams;
use cw_core::rng::Rng;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

mod presets;
mod sample;

pub use sample::*;

/// Receiver filter widths in Hz; `0` means no filter.
pub const RX_FILTER_WIDTHS: [f64; 8] = [0.0, 250.0, 300.0, 400.0, 500.0, 1000.0, 1800.0, 2400.0];

/// Distribution from which scenarios are drawn. Field order = draw order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScenarioDist {
    /// Probability of an empty text (noise only).
    pub p_empty: f64,
    /// Core speed range in WPM.
    pub wpm_core: (f64, f64),
    /// Wide speed range in WPM.
    pub wpm_wide: (f64, f64),
    /// Probability of drawing the speed from `wpm_core`.
    pub p_wpm_core: f64,
    /// Weights for Machine, Paddle, Bug, Straight.
    pub fist_weights: [f64; 4],
    /// Text duration range (min, max) in seconds.
    pub content_s: (f64, f64),
    /// Message kind weights (order of `MessageKind`).
    pub msg_weights: [f64; 8],
    /// Lead-in range in seconds.
    pub lead_in_s: (f64, f64),
    /// Lead-out range in seconds.
    pub lead_out_s: (f64, f64),
    /// Carrier pitch range in Hz.
    pub freq_hz: (f64, f64),
    /// Decoder tuning error range in Hz.
    pub tune_err_hz: (f64, f64),
    /// Probability of drawing the SNR from `snr_clean_db`.
    pub p_clean_snr: f64,
    /// SNR range in dB.
    pub snr_db: (f64, f64),
    /// Clean-SNR range in dB.
    pub snr_clean_db: (f64, f64),
    /// Envelope rise time range in ms.
    pub rise_ms: (f64, f64),
    /// Probability of chirp.
    pub p_chirp: f64,
    /// Probability of drift.
    pub p_drift: f64,
    /// Weights for None, Sine, Rayleigh, Rician.
    pub fading_weights: [f64; 4],
    /// Probability of QRM.
    pub p_qrm: f64,
    /// Probability of an extra zero-beat station.
    pub p_zero_beat: f64,
    /// Probability of impulsive QRN.
    pub p_impulses: f64,
    /// Probability of crash QRN.
    pub p_crashes: f64,
    /// Probability of a steady carrier.
    pub p_carrier: f64,
    /// Weights over `RX_FILTER_WIDTHS`.
    pub rx_filter_weights: [f64; 8],
    /// Weights for no AGC, fast, slow.
    pub agc_weights: [f64; 3],
    /// Output RMS range in dBFS.
    pub out_rms_dbfs: (f64, f64),
    /// Probability that a clip starts in the middle of the transmission (see `crop`); `0` for
    /// the original presets. Not part of the scenario draws.
    #[serde(default)]
    pub p_crop_start: f64,
    /// Range of the cut in seconds (min, max) when a clip is cropped.
    #[serde(default)]
    pub crop_start_s: (f64, f64),
    /// Probability of drawing the lead-in from `lead_in_alt_s` instead of `lead_in_s` (long
    /// stretches of noise before the signal). `0` for the original presets: then no extra random
    /// number is drawn and their streams are unchanged.
    #[serde(default)]
    pub p_lead_in_alt: f64,
    /// Alternative lead-in range in seconds (min, max).
    #[serde(default)]
    pub lead_in_alt_s: (f64, f64),
    /// Probability that a hand-keying operator (not a machine) has persistent habits (T11.2,
    /// [`Habit`]). `0` for the original presets: no extra random number is drawn.
    #[serde(default)]
    pub p_habit: f64,
    /// Range of `Habit::corr`.
    #[serde(default)]
    pub habit_corr: (f64, f64),
    /// Range of `Habit::dit_scale`.
    #[serde(default)]
    pub habit_dit_scale: (f64, f64),
    /// Probability of Farnsworth spacing (character gap from `farn_char_gap`, word gap 7/3 of it).
    #[serde(default)]
    pub p_farnsworth: f64,
    /// Character-gap range in dits for Farnsworth spacing.
    #[serde(default)]
    pub farn_char_gap: (f64, f64),
    /// Probability of a short word gap (only when the spacing is not Farnsworth).
    #[serde(default)]
    pub p_short_word_gap: f64,
    /// Word-gap range in dits for a short word gap.
    #[serde(default)]
    pub short_word_gap: (f64, f64),
    /// Share of all clips with a *medium* word gap drawn per clip from `gap_mid` (`train-v7`,
    /// SPEC §15.9). It applies only to clips that are neither Farnsworth nor
    /// short-gap ones (their own draws are unchanged), with the probability that makes the share of
    /// all clips equal to this value. `0` for the earlier presets: no extra draw.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub p_gap_mid: f64,
    /// Word-gap range in dits of a medium word gap (`train-v7`: 3.5-6).
    #[serde(default, skip_serializing_if = "is_zero_pair")]
    pub gap_mid: (f64, f64),
    /// Share of all clips whose operator fuses letters (`train-v8`, SPEC §15.10):
    /// some character gaps inside words are drawn from `fuse_gap` instead. Only for the primary
    /// station and non-machine fists, with the conditional probability that makes the share of
    /// all clips equal to this value. `0` for the earlier presets: no extra draw.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub p_fuse: f64,
    /// Probability that a character boundary inside a word is fused, in a fused clip
    /// (`train-v8`: 0.25).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fuse_boundary_p: f64,
    /// Fused-gap range in dits (`train-v8`: 1-2).
    #[serde(default, skip_serializing_if = "is_zero_pair")]
    pub fuse_gap: (f64, f64),
    /// Share of all clips with short dahs (`train-v8`): `dah_ratio` is drawn from `short_dah`.
    /// Primary station only, any fist kind. `0` for the earlier presets: no extra draw.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub p_short_dah: f64,
    /// Dah-length range in dits of a short-dah clip (`train-v8`: 2-2.5).
    #[serde(default, skip_serializing_if = "is_zero_pair")]
    pub short_dah: (f64, f64),
    /// Probability of a long clip: the text duration is aimed at a value drawn uniformly from
    /// `content_long_s` instead of coming from `content_s`.
    #[serde(default)]
    pub p_long_content: f64,
    /// Range of the target text duration of a long clip (min, max) in seconds.
    #[serde(default)]
    pub content_long_s: (f64, f64),
    /// Probability that the text is plain English words (`plain_words.txt`) instead of messages.
    #[serde(default)]
    pub p_plain_text: f64,
    /// Probability of drawing the lead-out from `lead_out_alt_s` instead of `lead_out_s` (long
    /// noise after the transmission, `train-v4`). `0` for the earlier presets: no extra draw.
    #[serde(default)]
    pub p_lead_out_alt: f64,
    /// Alternative lead-out range in seconds (min, max).
    #[serde(default)]
    pub lead_out_alt_s: (f64, f64),
    /// Probability that a text of at least two words has one long break at a word gap
    /// ([`Pause`], `train-v4`). `0` for the earlier presets: no extra draw.
    #[serde(default)]
    pub p_pause: f64,
    /// Range of the break in seconds (min, max).
    #[serde(default)]
    pub pause_s: (f64, f64),
    /// Index of real band noise (the data command `noise-index`, T17.5); `None` = Gaussian noise only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub noise_index: Option<String>,
    /// QRM stations are drawn around the centre of the decoder's channel (`freq + tune_err`),
    /// not around the transmitter, and farther from it than the labelled station is
    /// (`train-v5`): the labelled station is always the one nearest the centre. `false` for the
    /// earlier presets: they draw as before.
    #[serde(default, skip_serializing_if = "is_false")]
    pub qrm_from_centre: bool,
    /// The plain text uses `train_plain_words.txt` instead of the `stress-v1` list (`train-v5`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub train_plain_list: bool,
    /// A crop of the start never cuts through a character (`train-v5`): it moves to the nearest
    /// gap between characters.
    #[serde(default, skip_serializing_if = "is_false")]
    pub crop_on_gap: bool,
    /// A share of the clips drawn from another distribution (`train-v5`: 30% `train-v2`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mix: Option<Box<DistMix>>,
    /// The preset cannot be used without a noise index (`train-v3-noise`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub noise_index_required: bool,
    /// Probability that a clip takes its noise from the index (only with `noise_index`). `0`
    /// for the earlier presets: no extra draw.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub p_real_noise: f64,
    /// The `train-v6` texts (SPEC §15.6): digit, hyphen, prosign and `=` templates,
    /// `,` and `.` in plain text, and a hand-keyed correction with `<ERR>`. `false` for the
    /// earlier presets: they draw exactly as before.
    #[serde(default, skip_serializing_if = "is_false")]
    pub v6_text: bool,
    /// The speed of a clip is drawn again from the range of its keying kind when it falls
    /// outside it ([`FIST_WPM_RANGES`], `train-v6`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub fist_wpm_ranges: bool,
    /// Probability that a clip has no noise at all ([`NO_NOISE_SNR_DB`], `train-v6`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub p_no_noise: f64,
    /// Nearest distance in Hz of a QRM station from the centre of the channel (with
    /// `qrm_from_centre`); `0` = the earlier 20 Hz (`train-v6`: 35 Hz).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub qrm_min_hz: f64,
    /// Probability of one operator correction (`<ERR>`) in a hand-keyed clip with `v6_text`;
    /// `0` = [`P_CORRECTION`] (0.15, the earlier presets; `train-v9`: 0.05). The draw is the
    /// same one with a different threshold, so no random number is added.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub p_correction: f64,
    /// The `train-v10-draft` texts (T47.9, SPEC §15.15): plain text with short words (`A`, `I`, `U`,
    /// `AM` ... from `train_short_words.txt`) between the long ones, and the ragchew templates of
    /// `RAGCHEW_V10` besides the ones of `train-v6`. Needs `v6_text`. `false` for the earlier
    /// presets: they draw and serialise exactly as before (the field is not written then).
    #[serde(default, skip_serializing_if = "is_false")]
    pub v10_text: bool,
    /// Share of the clips of this distribution whose operator stretches some letter gaps inside
    /// words to the length of a word gap (`train-v10-draft` counter-examples, T47.15, SPEC §15.15).
    /// Only the primary station with a straight key or a bug, with the conditional probability that
    /// makes the share equal to this value (the mixed-in `train-v2` clips are not drawn from it). `0` for the earlier presets: no extra draw, field not written.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub p_stretch: f64,
    /// Probability that a character boundary inside a word is stretched, in a stretched clip.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub stretch_boundary_p: f64,
    /// Stretched-gap range in dits.
    #[serde(default, skip_serializing_if = "is_zero_pair")]
    pub stretch_gap: (f64, f64),
    /// Probability of a single short word in the plain text of a `v10_text` clip; `0` = the
    /// constant [`V10_P_SHORT`] (0.38). Set by the parameter `short=` of a preset spec
    /// ([`ScenarioDist::preset_with_params`], T47.19); the same draws with another threshold.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub v10_p_short: f64,
    /// Share of the clips of the main part (as `p_stretch`: primary station, straight key or bug,
    /// the conditional probability makes the share equal to this value) whose operator keys a word
    /// gap only `ratio_gap` times the character gap, with the correct label (T47.19, the parameter
    /// `ratio=` of a preset spec). `0` = no such clips, no extra draw, field not written.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub p_ratio: f64,
    /// Range of the ratio word gap / character gap of such a clip (`1.3`-`2.0`).
    #[serde(default, skip_serializing_if = "is_zero_pair")]
    pub ratio_gap: (f64, f64),
    /// Candidate SNR law of `train-v11-draft` (T64.3, T64.6): with this probability a clip that
    /// has noise takes its SNR as `snr_bound_db(wpm) + U(snr_near_margin)` (the margin over the
    /// bound of the detector at the clip's speed) instead of the SNR drawn by the main law. Drawn
    /// from an own stream, so every other draw of the clip is what it was; `0` = no extra draw,
    /// field not written (the earlier presets stay bit for bit).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub snr_near_p: f64,
    /// Range `(lo, hi)` in dB of the margin of the clips of `snr_near_p`.
    #[serde(default, skip_serializing_if = "is_zero_pair")]
    pub snr_near_margin: (f64, f64),
}

/// SNR in dB of the bound of the non-coherent detector at 28 WPM (`docs/results/t46-rozklad-dziury.md`, T46.2).
pub const SNR_BOUND_28_DB: f64 = -12.18;

/// Bound of the non-coherent detector at `wpm`: `-12.18 + 10 log10(wpm / 28)` dB (a fit to
/// T46.2 at 15, 20, 28 and 40 WPM; T64.3).
pub fn snr_bound_db(wpm: f64) -> f64 {
    SNR_BOUND_28_DB + 10.0 * (wpm / 28.0).log10()
}

/// Defaults of `train-v11-draft` (T64.3): `near`, `lo`, `hi`.
pub const V11_NEAR_DEFAULT: (f64, f64, f64) = (0.35, -1.0, 7.0);

/// Label of the random stream of the near-bound SNR draw (T64.6).
const SNR_NEAR_STREAM: u64 = 2124;

/// Keying kind -> speed range in WPM (`train-v6`): straight key, bug, paddle, machine.
pub const FIST_WPM_RANGES: [(FistKind, f64, f64); 4] = [
    (FistKind::Straight, 8.0, 25.0),
    (FistKind::Bug, 15.0, 38.0),
    (FistKind::Paddle, 12.0, 45.0),
    (FistKind::Machine, 8.0, 50.0),
];

/// SNR of a clip "without noise": the noise is 200 dB below the signal (about 1e-10 of its
/// amplitude), far below `f32` resolution of the signal and of the features.
pub const NO_NOISE_SNR_DB: f64 = 200.0;

/// Probability of one `<ERR>` correction in a hand-keyed `train-v6` clip (`p_correction == 0`).
pub const P_CORRECTION: f64 = 0.15;

fn is_false(v: &bool) -> bool {
    !*v
}

/// A share of the clips that come from another distribution.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DistMix {
    /// Probability that a clip is drawn from `with`.
    pub p: f64,
    /// The other distribution (its own `mix` is not used).
    pub with: ScenarioDist,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn is_zero_pair(v: &(f64, f64)) -> bool {
    v.0 == 0.0 && v.1 == 0.0
}

/// Smallest ratio of the word gap to the character gap of a clip with a medium word gap
/// (`train-v7`): the character gap is lowered to `word_gap / MID_GAP_RATIO` when it is longer,
/// so that a word gap is always the longer one (a label space needs a longer gap than the gaps
/// inside the word).
pub const MID_GAP_RATIO: f64 = 1.15;

/// Label of the random stream of the medium word-gap draw (`train-v7`).
const GAP_MID_STREAM: u64 = 2118;

/// Label of the random stream of the fused-letters draw (`train-v8`).
const FUSE_STREAM: u64 = 2120;

/// Label of the random stream of the stretched-gaps draw (`train-v10-draft`, T47.15).
const STRETCH_STREAM: u64 = 2122;

/// Label of the random stream of the small word-gap ratio draw (T47.19).
const RATIO_STREAM: u64 = 2123;

/// Range of `word_gap / char_gap` of the clips of the parameter `ratio=` (T47.19).
pub const RATIO_GAP_RANGE: (f64, f64) = (1.3, 2.0);

/// Error of a preset spec with parameters ([`ScenarioDist::preset_with_params`]).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SpecError {
    /// A parameter is not `key=value`, is repeated or has an unknown key.
    #[error("bad parameter '{0}' (known: short=P, ratio=P; train-v11-draft: near=P, lo=DB, hi=DB, wlo=WPM, whi=WPM, clean=1)")]
    BadParam(String),
    /// The value is not a number in range.
    #[error("parameter '{0}': value out of range (short, ratio: 0 < P < 1; near: 0 < P <= 1; lo, hi: -30..60 dB, lo < hi; wlo, whi: 8..50 WPM, wlo < whi; clean: 1)")]
    BadValue(String),
    /// The preset has no such feature (`short` needs the `v10_text` of the train-v10 family;
    /// `ratio` needs `v6_text`).
    #[error("preset '{0}' does not support the parameter '{1}'")]
    Unsupported(String, String),
    /// `p_ratio > 0` with an empty `ratio_gap` (the word gap would become 0), or a `ratio_gap`
    /// that is not a positive range above 1.
    #[error("p_ratio > 0 needs ratio_gap = (lo, hi) with 1 <= lo <= hi")]
    BadRatioRange,
    /// `p_ratio` together with `p_stretch`: both rewrite the gaps of the same clips and the shares
    /// would no longer be the stated ones, so the combination is refused.
    #[error("p_ratio cannot be combined with p_stretch")]
    RatioWithStretch,
    /// `snr_near_p` outside `[0, 1]`, or `snr_near_p > 0` with a margin that is not a range
    /// `lo < hi` (`train-v11-draft`, T64.6).
    #[error("snr_near_p must be in [0, 1], and snr_near_p > 0 needs snr_near_margin = (lo, hi) with lo < hi")]
    BadSnrNear,
}

/// Label of the random stream of the short-dah draw (`train-v8`).
const SHORT_DAH_STREAM: u64 = 2121;

impl ScenarioDist {
    /// The distribution that draws example `seed`: `self`, or the one mixed in for that seed.
    /// The crop and the scenario of an example must come from the same one.
    pub fn effective(&self, seed: u64) -> &ScenarioDist {
        match &self.mix {
            Some(m) if Rng::from_seed(seed).fork(901).bool(m.p) => &m.with,
            _ => self,
        }
    }

    /// Names accepted by [`ScenarioDist::preset`].
    pub const PRESET_NAMES: [&'static str; 14] = [
        "train-v1",
        "train-v2",
        "train-v3",
        "train-v3-noise",
        "train-v4",
        "train-v5",
        "train-v6",
        "train-v7",
        "train-v8",
        "train-v9",
        "train-v10-draft",
        "train-v10",
        "train-v11",
        "train-easy",
    ];

    /// Preset by name (one of [`ScenarioDist::PRESET_NAMES`]).
    pub fn preset(name: &str) -> Option<Self> {
        match name {
            "train-v1" => Some(Self::train_v1()),
            "train-v2" => Some(Self::train_v2()),
            "train-v3" => Some(Self::train_v3()),
            "train-v3-noise" => Some(Self::train_v3_noise()),
            "train-v4" => Some(Self::train_v4()),
            "train-v5" => Some(Self::train_v5()),
            "train-v6" => Some(Self::train_v6()),
            "train-v7" => Some(Self::train_v7()),
            "train-v8" => Some(Self::train_v8()),
            "train-v9" => Some(Self::train_v9()),
            "train-v10-draft" => Some(Self::train_v10_draft()),
            "train-v10" => Some(Self::train_v10()),
            "train-v11" => Some(Self::train_v11()),
            // a variant for one trial (T47.15): accepted here, not listed in `PRESET_NAMES`
            "train-v10-draft-stretch" => Some(Self::train_v10_draft_stretch()),
            "train-v9-stretch" => Some(Self::train_v9_stretch()),
            "train-easy" => Some(Self::train_easy()),
            _ => None,
        }
    }

    /// Checks the ratio fields of a distribution (and of its mixed-in part): `p_ratio > 0` needs
    /// `ratio_gap = (lo, hi)` with `1 <= lo <= hi`, and is refused together with `p_stretch`.
    /// Also checks the near-bound SNR law (T64.6): `0 <= snr_near_p <= 1`, and `snr_near_p > 0`
    /// needs `snr_near_margin = (lo, hi)` with `lo < hi`.
    pub fn check_ratio(&self) -> Result<(), SpecError> {
        let (lo, hi) = self.snr_near_margin;
        if !(0.0..=1.0).contains(&self.snr_near_p)
            || (self.snr_near_p > 0.0 && !(lo.is_finite() && hi.is_finite() && lo < hi))
        {
            return Err(SpecError::BadSnrNear);
        }
        if self.p_ratio > 0.0 {
            let (lo, hi) = self.ratio_gap;
            if !(lo >= 1.0 && hi >= lo) {
                return Err(SpecError::BadRatioRange);
            }
            if self.p_stretch > 0.0 {
                return Err(SpecError::RatioWithStretch);
            }
        }
        match &self.mix {
            Some(m) => m.with.check_ratio(),
            None => Ok(()),
        }
    }

    /// Preset with parameters (T47.19): `name[@short=P][@ratio=P]`, e.g.
    /// `train-v10-draft@short=0.20@ratio=0.15`. `None` when the base name is not a preset (the caller
    /// may try a file); a spec without `@` is [`ScenarioDist::preset`] exactly.
    ///
    /// - `short=P` sets `v10_p_short` (probability of a single short word in plain text, default
    ///   0.38; main part and the mixed-in clips); needs `v10_text`.
    /// - `ratio=P` sets `p_ratio = P` and `ratio_gap =` [`RATIO_GAP_RANGE`] (share of the main part
    ///   whose word gap is 1.3-2.0 times the character gap); needs `v6_text`.
    ///
    /// `train-v11-draft` (T64.6, SPEC §15.16) is `train-v10` with the near-bound SNR law
    /// (`snr_near_p`, `snr_near_margin`; defaults [`V11_NEAR_DEFAULT`]) and accepts besides:
    ///
    /// - `near=P` (0 < P <= 1; `1` = every clip with noise), `lo=DB`, `hi=DB` (-30..60, `lo < hi`);
    /// - for the measurement arms of T64.5 only: `wlo=WPM`, `whi=WPM` (8..50, both or none,
    ///   `wlo < whi`; the fist kinds whose own range is narrower still re-draw outside it) and
    ///   `clean=1` (machine key only, no fading, QRM, impulses, crashes or carriers).
    ///
    /// Without parameters nothing changes, so every stream stays what it was (`train-v11-draft`
    /// without parameters is `train-v10` with the default law). The spec string is the full
    /// record of the parameters (it is stored in the training configuration).
    pub fn preset_with_params(spec: &str) -> Result<Option<Self>, SpecError> {
        let mut parts = spec.split('@');
        let name = parts.next().unwrap_or("");
        let v11 = name == "train-v11-draft";
        let Some(mut d) = Self::preset(if v11 { "train-v10" } else { name }) else {
            return Ok(None);
        };
        if v11 {
            d.set_snr_near(V11_NEAR_DEFAULT.0, (V11_NEAR_DEFAULT.1, V11_NEAR_DEFAULT.2));
        }
        let (mut seen_short, mut seen_ratio) = (false, false);
        let mut seen = Vec::new();
        for part in parts {
            let (key, val) = part
                .split_once('=')
                .ok_or_else(|| SpecError::BadParam(part.to_string()))?;
            if matches!(key, "near" | "lo" | "hi" | "wlo" | "whi" | "clean") {
                if !v11 {
                    return Err(SpecError::Unsupported(name.into(), key.into()));
                }
                if seen.contains(&key) {
                    return Err(SpecError::BadParam(part.to_string()));
                }
                seen.push(key);
                let v: f64 = val
                    .parse()
                    .ok()
                    .filter(|v: &f64| v.is_finite())
                    .ok_or_else(|| SpecError::BadValue(part.to_string()))?;
                let ok = match key {
                    "near" => v > 0.0 && v <= 1.0,
                    "lo" | "hi" => (-30.0..=60.0).contains(&v),
                    // the range of the machine key (`FIST_WPM_RANGES`) and of `wpm_wide`: wider
                    // values would be re-drawn silently
                    "wlo" | "whi" => (8.0..=50.0).contains(&v),
                    _ => v == 1.0,
                };
                if !ok {
                    return Err(SpecError::BadValue(part.to_string()));
                }
                let (near, (lo, hi)) = (d.snr_near_p, d.snr_near_margin);
                match key {
                    "near" => d.set_snr_near(v, (lo, hi)),
                    "lo" => d.set_snr_near(near, (v, hi)),
                    "hi" => d.set_snr_near(near, (lo, v)),
                    _ => {}
                }
                continue;
            }
            let v: f64 = val
                .parse()
                .ok()
                .filter(|v: &f64| *v > 0.0 && *v < 1.0)
                .ok_or_else(|| SpecError::BadValue(part.to_string()))?;
            match key {
                "short" if !seen_short => {
                    seen_short = true;
                    if !d.v10_text {
                        return Err(SpecError::Unsupported(name.into(), key.into()));
                    }
                    d.v10_p_short = v;
                    if let Some(m) = d.mix.as_mut() {
                        m.with.v10_p_short = v;
                    }
                }
                "ratio" if !seen_ratio => {
                    seen_ratio = true;
                    if !d.v6_text {
                        return Err(SpecError::Unsupported(name.into(), key.into()));
                    }
                    d.p_ratio = v;
                    d.ratio_gap = RATIO_GAP_RANGE;
                }
                _ => return Err(SpecError::BadParam(part.to_string())),
            }
        }
        if v11 {
            let (lo, hi) = d.snr_near_margin;
            if lo >= hi {
                return Err(SpecError::BadValue(format!("lo={lo}@hi={hi}")));
            }
            let wlo = Self::spec_value(spec, "wlo");
            let whi = Self::spec_value(spec, "whi");
            match (wlo, whi) {
                (Some(a), Some(b)) if a < b => d.narrow_wpm(a, b),
                (None, None) => {}
                (a, b) => return Err(SpecError::BadValue(format!("wlo={a:?}@whi={b:?}"))),
            }
            if Self::spec_value(spec, "clean").is_some() {
                d.narrow_clean();
            }
        }
        d.check_ratio()?;
        Ok(Some(d))
    }

    /// Value of the parameter `key` of a preset spec (already validated), if present.
    fn spec_value(spec: &str, key: &str) -> Option<f64> {
        spec.split('@')
            .skip(1)
            .filter_map(|p| p.split_once('='))
            .find(|(k, _)| *k == key)
            .and_then(|(_, v)| v.parse().ok())
    }

    /// Sets the near-bound SNR law on the distribution and on its mixed-in distribution.
    fn set_snr_near(&mut self, p: f64, margin: (f64, f64)) {
        self.snr_near_p = p;
        self.snr_near_margin = margin;
        if let Some(m) = self.mix.as_mut() {
            m.with.snr_near_p = p;
            m.with.snr_near_margin = margin;
        }
    }

    /// Measurement arms of T64.5 (`wlo=`, `whi=`): all clips at one speed range (the fist kinds
    /// still re-draw a speed outside their own range).
    fn narrow_wpm(&mut self, lo: f64, hi: f64) {
        let apply = |d: &mut ScenarioDist| {
            d.wpm_core = (lo, hi);
            d.wpm_wide = (lo, hi);
            d.p_wpm_core = 1.0;
        };
        apply(self);
        if let Some(m) = self.mix.as_mut() {
            apply(&mut m.with);
        }
    }

    /// Measurement arms of T64.5 (`clean=1`): machine key only, no fading, no interference, no
    /// impulses, crashes or carriers (the conditions of the M46 ladder).
    fn narrow_clean(&mut self) {
        let apply = |d: &mut ScenarioDist| {
            d.fist_weights = [1.0, 0.0, 0.0, 0.0];
            d.fading_weights = [1.0, 0.0, 0.0, 0.0];
            d.p_qrm = 0.0;
            d.p_zero_beat = 0.0;
            d.p_impulses = 0.0;
            d.p_crashes = 0.0;
            d.p_carrier = 0.0;
        };
        apply(self);
        if let Some(m) = self.mix.as_mut() {
            apply(&mut m.with);
        }
    }
}

#[cfg(test)]
mod tests;
