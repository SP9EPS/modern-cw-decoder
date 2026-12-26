//! `cw-cli bench --suite qrn-v1` (T31.2, phase 1): interference that is not keying.
//!
//! The decoder runs in `Multi` mode (8 channels, the `cw-cli decode` and app default). Per clip
//! every channel the engine opened is assigned to a source by the frequency it opened at
//! (SPEC §15.13): the CW station (within [`SRC_TOL_HZ`] of its tone), the interferer
//! (within [`SRC_TOL_HZ`] of the band it occupies) or neither (`noise`: a track on noise). The
//! measures are counted from the characters of the channels by that assignment: junk characters
//! (those of `interf` and `noise` channels, with the `T` among them and the characters inside runs
//! of three or more `T`), channels opened on the interferer, and for CW clips whether the
//! station got a channel (`cw_lost`), whether its callsign is a word of a channel's text and
//! the CER of the text of its channels.
//!
//! Besides the scores every channel gets features a rejection rule could compute causally: from
//! the channel's own 4 ms envelope (the level of feature `idx 1`, a 32 ms window on the channel's
//! bin; [`env_features`]) the duty cycle, the crossing rate, the lengths of the high and low
//! states, the share of states shorter than one dit at the channel's speed, the longest high
//! state and the 1:3 dit/dah structure; from the decoder's output the confidence, the share of
//! `T` and `E`, the stability of the speed estimate and the character rate. They are computed
//! over the first 15 s, the first 30 s and the whole life of the channel (the first 2 s are
//! skipped: the noise reference is cold) and go to `--dump-clips`; they describe, never change,
//! the decoding.

use crate::bench_leak::{decode_channels_ex, tchars, ChanRec};
use crate::cmd_bench::{git_commit, parallel, BenchArgs};
use anyhow::{bail, Context, Result};
use cw_core::decoder::chars_to_string;
use cw_core::rng::{mix, Rng};
use cw_core::score::{bootstrap_ratio_ci, CerAccum};
use cw_core::token::SPACE;
use cw_engine::envelope::{env_features, EnvFeat};
use cw_engine::DecoderKind;
use cw_sim::qrn::{qrn_cells, qrn_clip, QrnCell, QRN_CLIPS, QRN_SEED};
use serde_json::json;
use std::time::Instant;

/// Bootstrap replicates of every interval (SPEC §11).
const REPS: u32 = 2000;
/// A channel is on a source when it opened within this distance (Hz) of it.
pub(crate) const SRC_TOL_HZ: f64 = 15.0;
/// Horizons of the features in seconds after the channel opened (the last one is the whole life).
pub(crate) const HORIZONS_S: [f64; 3] = [15.0, 30.0, f64::INFINITY];
/// Names of the horizons in the dump.
pub(crate) const HORIZON_NAMES: [&str; 3] = ["h15", "h30", "all"];
/// Interval (chunks) at which the speed estimate is sampled (`bench_leak`'s `SNAP_EVERY`), in s.
const SNAP_S: f64 = 16.0 * 256.0 / 8000.0;

/// Which source a channel is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Src {
    Cw,
    Interf,
    Noise,
}

impl Src {
    fn name(self) -> &'static str {
        match self {
            Src::Cw => "cw",
            Src::Interf => "interf",
            Src::Noise => "noise",
        }
    }
}

/// What a clip is scored against.
pub(crate) struct QTruth {
    pub(crate) cw_freq: Option<f64>,
    pub(crate) cw_text: String,
    pub(crate) cw_call: Option<String>,
    /// Lowest and highest frequency of the interferer.
    pub(crate) interf: Option<(f64, f64)>,
}

/// Features of the decoder's output over a horizon.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CharFeat {
    pub(crate) n_chars: usize,
    pub(crate) conf_mean: Option<f64>,
    /// Share of `T` and `E` among the characters (spaces left out).
    pub(crate) frac_te: Option<f64>,
    /// Coefficient of variation of the speed estimate and its mean.
    pub(crate) wpm_cv: Option<f64>,
    pub(crate) wpm_mean: Option<f64>,
    /// Characters per second of the horizon window.
    pub(crate) chars_per_s: f64,
}

fn char_feat(c: &ChanRec, horizon_s: f64) -> CharFeat {
    let t_end = c.open_s + horizon_s;
    let chars: Vec<_> = c
        .chars
        .iter()
        .filter(|x| x.token != SPACE && x.time_s <= t_end)
        .collect();
    let n = chars.len();
    let conf_mean =
        (n > 0).then(|| chars.iter().map(|x| f64::from(x.confidence)).sum::<f64>() / n as f64);
    let te = chars
        .iter()
        .filter(|x| matches!(chars_to_string(std::slice::from_ref(x)).trim(), "T" | "E"))
        .count();
    let wpms: Vec<f64> = c
        .snaps
        .iter()
        .filter(|s| f64::from(s.k) * SNAP_S <= t_end)
        .filter_map(|s| s.wpm.map(f64::from))
        .collect();
    let wpm_mean = (!wpms.is_empty()).then(|| wpms.iter().sum::<f64>() / wpms.len() as f64);
    let wpm_cv = wpm_mean.filter(|m| *m > 0.0 && wpms.len() >= 4).map(|m| {
        let var = wpms.iter().map(|w| (w - m).powi(2)).sum::<f64>() / wpms.len() as f64;
        var.sqrt() / m
    });
    let life = c.close_s.unwrap_or(c.open_s + horizon_s.min(1e6));
    let span = (life - c.open_s).min(horizon_s).max(1.0);
    CharFeat {
        n_chars: n,
        conf_mean,
        frac_te: (n > 0).then_some(te as f64 / n as f64),
        wpm_cv,
        wpm_mean,
        chars_per_s: n as f64 / span,
    }
}

/// A channel with its class and features.
#[derive(Clone, Debug)]
pub(crate) struct QChan {
    pub(crate) id: u32,
    pub(crate) src: Src,
    pub(crate) open_freq: f64,
    pub(crate) open_s: f64,
    pub(crate) close_s: Option<f64>,
    pub(crate) first_s: f64,
    pub(crate) n_chars: usize,
    pub(crate) text: String,
    pub(crate) t_chars: usize,
    pub(crate) t_run_chars: usize,
    pub(crate) trk_snr: Option<f64>,
    pub(crate) hz: [(Option<EnvFeat>, CharFeat); 3],
    /// Features at the extra horizons of `--dump-horizons` (name `h<seconds>`).
    pub(crate) hz_extra: Vec<(String, Option<EnvFeat>, CharFeat)>,
    /// Stream time at which the interference guard silenced the channel (T31.2).
    pub(crate) muted_s: Option<f64>,
    /// The guard's decision on the channel (features at the decision, characters before it).
    pub(crate) qrn_dec: Option<cw_engine::QrnDecision>,
}

/// Assign a channel's opening frequency to a source.
pub(crate) fn classify(freq: f64, truth: &QTruth) -> Src {
    let d_cw = truth.cw_freq.map(|f| (freq - f).abs());
    let d_int = truth.interf.map(|(lo, hi)| {
        if freq < lo {
            lo - freq
        } else if freq > hi {
            freq - hi
        } else {
            0.0
        }
    });
    match (d_cw, d_int) {
        (Some(a), Some(b)) if a <= SRC_TOL_HZ && a <= b => Src::Cw,
        (Some(a), None) if a <= SRC_TOL_HZ => Src::Cw,
        (_, Some(b)) if b <= SRC_TOL_HZ => Src::Interf,
        _ => Src::Noise,
    }
}

/// Characters of `s` (spaces dropped) that stand in runs of at least three `T`.
pub(crate) fn t_run_chars(s: &str) -> usize {
    let mut total = 0;
    let mut run = 0;
    for c in s.chars().filter(|c| *c != ' ').chain(std::iter::once('\0')) {
        if c == 'T' {
            run += 1;
        } else {
            if run >= 3 {
                total += run;
            }
            run = 0;
        }
    }
    total
}

/// Extra horizons (seconds) of the features in the dump (`--dump-horizons`); empty by default, so
/// the dump of the baseline is unchanged.
static DUMP_HORIZONS: std::sync::Mutex<Vec<f64>> = std::sync::Mutex::new(Vec::new());

fn dump_horizons() -> Vec<f64> {
    DUMP_HORIZONS.lock().map(|g| g.clone()).unwrap_or_default()
}

/// Sets the extra horizons of the dump (seconds, each from 1 to 120).
pub(crate) fn set_dump_horizons(spec: Option<&str>) -> Result<()> {
    let mut v = Vec::new();
    for p in spec
        .unwrap_or("")
        .split(',')
        .filter(|p| !p.trim().is_empty())
    {
        let h: f64 = p
            .trim()
            .parse()
            .with_context(|| format!("--dump-horizons: `{p}` is not a number"))?;
        if !(h.is_finite() && (1.0..=120.0).contains(&h)) {
            bail!("--dump-horizons: {h} is outside 1 to 120 s");
        }
        v.push(h);
    }
    if let Ok(mut g) = DUMP_HORIZONS.lock() {
        *g = v;
    }
    Ok(())
}

/// Classify the channels of a clip and compute their features.
pub(crate) fn analyse(
    chans: &[ChanRec],
    levels: &[Vec<f32>],
    tracks_snr: &[Option<f64>],
    truth: &QTruth,
) -> Vec<QChan> {
    chans
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let tc = tchars(&c.chars);
            let text = chars_to_string(&c.chars);
            let nospace: String = text.chars().filter(|x| *x != ' ').collect();
            let lvl: &[f32] = levels.get(i).map_or(&[], |v| v.as_slice());
            let hz = HORIZONS_S.map(|h| {
                let cf = char_feat(c, h);
                (env_features(lvl, cf.wpm_mean, h), cf)
            });
            QChan {
                id: c.id,
                src: classify(c.open_freq, truth),
                open_freq: c.open_freq,
                open_s: c.open_s,
                close_s: c.close_s,
                first_s: tc.first().map_or(f64::NAN, |x| x.t0),
                n_chars: tc.len(),
                t_chars: nospace.chars().filter(|x| *x == 'T').count(),
                t_run_chars: t_run_chars(&text),
                text,
                trk_snr: tracks_snr.get(i).copied().flatten(),
                hz,
                hz_extra: dump_horizons()
                    .into_iter()
                    .map(|h| {
                        let cf = char_feat(c, h);
                        (format!("h{h}"), env_features(lvl, cf.wpm_mean, h), cf)
                    })
                    .collect(),
                muted_s: c.qrn_muted,
                qrn_dec: c.qrn_dec,
            }
        })
        .collect()
}

/// Counters of one clip, or the sum of many.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct QrnMeasure {
    pub(crate) clips: u64,
    pub(crate) audio_s: f64,
    pub(crate) channels: u64,
    pub(crate) ch_cw: u64,
    pub(crate) ch_interf: u64,
    pub(crate) ch_noise: u64,
    /// Channels without a character.
    pub(crate) ch_silent: u64,
    /// Characters of the channels on each source.
    pub(crate) chars_cw: u64,
    pub(crate) chars_interf: u64,
    pub(crate) chars_noise: u64,
    /// `T` among the characters of `interf` and `noise` channels, and those in runs of >= 3.
    pub(crate) junk_t: u64,
    pub(crate) junk_t_run: u64,
    /// Channels of `interf`/`noise` with at least 8 characters.
    pub(crate) junk_ch8: u64,
    /// Clips with at least one channel on the interferer.
    pub(crate) interf_clips: u64,
    /// Clips with an `interf`/`noise` channel of at least 8 characters.
    pub(crate) junk_clips8: u64,
    /// CW clips, clips whose station got no channel, reference characters, errors, clips whose
    /// callsign is a word of a channel on the station / of any channel.
    pub(crate) cw_clips: u64,
    pub(crate) cw_lost: u64,
    pub(crate) cw_ref: u64,
    pub(crate) cw_err: u64,
    pub(crate) call_cw: u64,
    pub(crate) call_any: u64,
    /// Channels silenced by the interference guard (T31.2): on the station, on interferer/noise.
    pub(crate) muted_cw: u64,
    pub(crate) muted_junk: u64,
    /// CW clips in which a channel on the station was silenced, and those in which the station
    /// has no channel or a silenced one (T31.2, Q3).
    pub(crate) cw_silenced: u64,
    pub(crate) cw_lost_or_silenced: u64,
}

macro_rules! add_fields {
    ($s:ident, $o:ident, $($f:ident),*) => { $( $s.$f += $o.$f; )* };
}

impl QrnMeasure {
    pub(crate) fn add(&mut self, o: &QrnMeasure) {
        add_fields!(
            self,
            o,
            clips,
            audio_s,
            channels,
            ch_cw,
            ch_interf,
            ch_noise,
            ch_silent,
            chars_cw,
            chars_interf,
            chars_noise,
            junk_t,
            junk_t_run,
            junk_ch8,
            interf_clips,
            junk_clips8,
            cw_clips,
            cw_lost,
            cw_ref,
            cw_err,
            call_cw,
            call_any,
            muted_cw,
            muted_junk,
            cw_silenced,
            cw_lost_or_silenced
        );
    }

    fn per_min(&self, n: u64) -> f64 {
        n as f64 * 60.0 / self.audio_s.max(1e-9)
    }

    /// Characters of the channels that are not on the CW station.
    pub(crate) fn junk_chars(&self) -> u64 {
        self.chars_interf + self.chars_noise
    }

    fn ratio(num: u64, den: u64) -> Option<f64> {
        (den > 0).then_some(num as f64 / den as f64)
    }

    /// The counters as JSON; with `guard` (the interference guard is on) also those of the guard.
    pub(crate) fn to_json(&self, guard: bool) -> serde_json::Value {
        let mut j = json!({
            "clips": self.clips, "audio_s": self.audio_s,
            "channels": self.channels, "channels_per_clip": self.channels as f64 / self.clips.max(1) as f64,
            "channels_cw": self.ch_cw, "channels_interf": self.ch_interf, "channels_noise": self.ch_noise,
            "channels_silent": self.ch_silent,
            "interf_channels_per_min": self.per_min(self.ch_interf),
            "noise_channels_per_min": self.per_min(self.ch_noise),
            "chars_cw": self.chars_cw, "chars_interf": self.chars_interf, "chars_noise": self.chars_noise,
            "junk_chars": self.junk_chars(), "junk_chars_per_min": self.per_min(self.junk_chars()),
            "junk_t": self.junk_t, "junk_t_per_min": self.per_min(self.junk_t),
            "junk_t_run_chars": self.junk_t_run, "junk_t_run_per_min": self.per_min(self.junk_t_run),
            "junk_channels_ge8": self.junk_ch8,
            "interf_clips": self.interf_clips, "junk_clips_ge8": self.junk_clips8,
            "cw_clips": self.cw_clips, "cw_lost": self.cw_lost,
            "cw_lost_rate": Self::ratio(self.cw_lost, self.cw_clips),
            "cw_ref_chars": self.cw_ref, "cw_err": self.cw_err,
            "cw_cer": Self::ratio(self.cw_err, self.cw_ref),
            "call_found": self.call_cw, "call_found_any": self.call_any,
            "call_recall": Self::ratio(self.call_cw, self.cw_clips),
            "call_recall_any": Self::ratio(self.call_any, self.cw_clips),
        });
        if guard {
            j["muted_cw_channels"] = json!(self.muted_cw);
            j["muted_junk_channels"] = json!(self.muted_junk);
            j["cw_silenced"] = json!(self.cw_silenced);
            j["cw_lost_or_silenced"] = json!(self.cw_lost_or_silenced);
            j["cw_lost_or_silenced_rate"] =
                json!(Self::ratio(self.cw_lost_or_silenced, self.cw_clips));
        }
        j
    }
}

fn has_token(text: &str, call: &str) -> bool {
    text.split_whitespace().any(|t| t == call)
}

/// Score a clip from its classified channels.
pub(crate) fn measure(chans: &[QChan], truth: &QTruth, audio_s: f64) -> QrnMeasure {
    let mut m = QrnMeasure {
        clips: 1,
        audio_s,
        channels: chans.len() as u64,
        ..QrnMeasure::default()
    };
    for c in chans {
        m.ch_silent += u64::from(c.n_chars == 0);
        if c.muted_s.is_some() {
            if c.src == Src::Cw {
                m.muted_cw += 1;
            } else {
                m.muted_junk += 1;
            }
        }
        match c.src {
            Src::Cw => {
                m.ch_cw += 1;
                m.chars_cw += c.n_chars as u64;
            }
            Src::Interf | Src::Noise => {
                if c.src == Src::Interf {
                    m.ch_interf += 1;
                    m.chars_interf += c.n_chars as u64;
                } else {
                    m.ch_noise += 1;
                    m.chars_noise += c.n_chars as u64;
                }
                m.junk_t += c.t_chars as u64;
                m.junk_t_run += c.t_run_chars as u64;
                m.junk_ch8 += u64::from(c.n_chars >= 8);
            }
        }
    }
    m.interf_clips = u64::from(m.ch_interf > 0);
    m.junk_clips8 = u64::from(chans.iter().any(|c| c.src != Src::Cw && c.n_chars >= 8));
    if let Some(call) = &truth.cw_call {
        let mut home: Vec<&QChan> = chans.iter().filter(|c| c.src == Src::Cw).collect();
        home.sort_by(|a, b| a.first_s.total_cmp(&b.first_s).then(a.id.cmp(&b.id)));
        let hyp = home
            .iter()
            .map(|c| c.text.trim())
            .collect::<Vec<_>>()
            .join(" ");
        let mut acc = CerAccum::default();
        acc.add_no_space(&truth.cw_text, &hyp);
        m.cw_clips = 1;
        m.cw_lost = u64::from(home.is_empty());
        m.cw_silenced = u64::from(home.iter().any(|c| c.muted_s.is_some()));
        m.cw_lost_or_silenced = u64::from(home.is_empty() || m.cw_silenced > 0);
        m.cw_ref = acc.ref_len;
        m.cw_err = acc.errors;
        m.call_cw = u64::from(home.iter().any(|c| has_token(&c.text, call)));
        m.call_any = u64::from(chans.iter().any(|c| has_token(&c.text, call)));
    }
    m
}

fn truth_of(scene: &cw_sim::qrn::QrnScene, labels: &cw_sim::scenario::Labels) -> QTruth {
    QTruth {
        cw_freq: scene
            .callsign
            .as_ref()
            .map(|_| scene.scenario.primary.tx.freq_hz),
        cw_text: labels.text.clone(),
        cw_call: scene.callsign.clone(),
        interf: scene
            .sources
            .first()
            .map(cw_sim::qrn::QrnSource::freq_range_hz),
    }
}

struct ClipResult {
    m: QrnMeasure,
    chans: Vec<QChan>,
    truth: QTruth,
    audio_s: f64,
    decode_s: f64,
}

fn run_clip(
    cell: &QrnCell,
    clip: u32,
    decoder: &DecoderKind,
    afc_capture: Option<bool>,
    dump: bool,
) -> Result<ClipResult> {
    let (scene, audio, labels) = qrn_clip(cell, clip);
    let truth = truth_of(&scene, &labels);
    let (chans, _tracks, levels, dt) = decode_channels_ex(&audio, decoder, afc_capture, dump)?;
    // mean level of the detector track a channel reads (snapshots of `bench_leak`)
    let trk: Vec<Option<f64>> = chans
        .iter()
        .map(|c| {
            let v: Vec<f64> = c
                .snaps
                .iter()
                .filter_map(|s| s.track.map(|t| f64::from(t.1)))
                .collect();
            (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
        })
        .collect();
    let qchans = analyse(&chans, &levels, &trk, &truth);
    let m = measure(&qchans, &truth, labels.duration_s);
    Ok(ClipResult {
        m,
        chans: qchans,
        truth,
        audio_s: labels.duration_s,
        decode_s: dt,
    })
}

fn opt(v: Option<f64>) -> serde_json::Value {
    match v {
        Some(x) if x.is_finite() => json!((x * 1e4).round() / 1e4),
        _ => serde_json::Value::Null,
    }
}

fn env_json(e: &Option<EnvFeat>) -> serde_json::Value {
    let Some(e) = e else {
        return serde_json::Value::Null;
    };
    json!({
        "window_s": opt(Some(e.window_s)), "contrast": opt(Some(e.contrast)),
        "duty": opt(Some(e.duty)), "cross_rate": opt(Some(e.cross_rate)),
        "med_state_ms": opt(Some(e.med_state_ms)), "med_high_ms": opt(Some(e.med_high_ms)),
        "med_low_ms": opt(Some(e.med_low_ms)), "frac_short_dit": opt(e.frac_short_dit),
        "frac_high_lt30": opt(Some(e.frac_high_lt30)), "longest_high_s": opt(Some(e.longest_high_s)),
        "n_high": e.n_high, "dd_ratio": opt(e.dd_ratio), "dd_sep": opt(e.dd_sep),
        "fit13": opt(e.fit13),
    })
}

fn chan_json(c: &QChan) -> serde_json::Value {
    let mut hz = serde_json::Map::new();
    for (name, (env, ch)) in HORIZON_NAMES.iter().zip(&c.hz) {
        hz.insert(
            (*name).to_string(),
            json!({
                "env": env_json(env), "n_chars": ch.n_chars, "conf_mean": opt(ch.conf_mean),
                "frac_te": opt(ch.frac_te), "wpm_cv": opt(ch.wpm_cv), "wpm_mean": opt(ch.wpm_mean),
                "chars_per_s": opt(Some(ch.chars_per_s)),
            }),
        );
    }
    for (name, env, ch) in &c.hz_extra {
        hz.insert(
            name.clone(),
            json!({
                "env": env_json(env), "n_chars": ch.n_chars, "conf_mean": opt(ch.conf_mean),
                "frac_te": opt(ch.frac_te), "wpm_cv": opt(ch.wpm_cv), "wpm_mean": opt(ch.wpm_mean),
                "chars_per_s": opt(Some(ch.chars_per_s)),
            }),
        );
    }
    let mut j = json!({
        "id": c.id, "src": c.src.name(), "open_freq": opt(Some(c.open_freq)),
        "open_s": opt(Some(c.open_s)), "close_s": opt(c.close_s), "first_s": opt(Some(c.first_s)),
        "n_chars": c.n_chars, "t_chars": c.t_chars, "t_run_chars": c.t_run_chars,
        "trk_snr": opt(c.trk_snr), "feat": hz,
        "text": c.text.chars().take(160).collect::<String>(),
    });
    if let Some(t) = c.muted_s {
        j["muted_s"] = opt(Some(t));
    }
    if let Some(d) = &c.qrn_dec {
        let mut f = serde_json::Map::new();
        for (name, v) in cw_engine::QrnFeature::ALL.iter().zip(d.values) {
            f.insert(name.name().to_string(), opt(v));
        }
        j["qrn"] = json!({
            "time_s": opt(Some(d.time_s)), "fired": d.fired, "chars": d.chars, "feat": f,
        });
    }
    j
}

fn group_of(c: &QrnCell) -> &'static str {
    c.group.name()
}

fn fading_name(c: &QrnCell) -> &'static str {
    use cw_sim::fading::Fading;
    match c.cw.as_ref().map(|w| &w.fading) {
        None | Some(Fading::None) => "none",
        Some(Fading::Sine { .. }) => "sine",
        Some(Fading::Rayleigh { .. }) => "rayleigh",
        Some(Fading::Rician { .. }) => "rician",
    }
}

fn pct(v: Option<f64>) -> String {
    v.map_or("-".to_string(), |x| format!("{:.1}", 100.0 * x))
}

/// Run the suite.
pub(crate) fn run(
    a: &BenchArgs,
    kind: &DecoderKind,
    decoder_name: &str,
    clips: u32,
    threads: usize,
) -> Result<()> {
    if a.context || a.tune || a.auto_tune || a.conds.is_some() {
        bail!("--context, --tune, --auto-tune and --conds do not apply to qrn-v1");
    }
    if clips < QRN_CLIPS {
        eprintln!(
            "warning: {clips} clips per cell; the suite is defined with {QRN_CLIPS} (use --clips {QRN_CLIPS})"
        );
    }
    set_dump_horizons(a.dump_horizons.as_deref())?;
    let guard_on = a.qrn_guard.qrn_guard;
    let cells = qrn_cells();
    let jobs: Vec<(usize, u32)> = (0..cells.len())
        .flat_map(|ci| (0..clips).map(move |k| (ci, k)))
        .collect();
    let wall = Instant::now();
    let capture = a.capture_override();
    let dump = a.dump_clips.is_some();
    let results = parallel(jobs.len(), threads, |i| {
        let (ci, k) = jobs[i];
        run_clip(&cells[ci], a.clip_start + k, kind, capture, dump)
    })?;
    let mut out_cells = Vec::new();
    let mut total = QrnMeasure::default();
    let mut by_group: Vec<(String, QrnMeasure)> = Vec::new();
    let mut by_kind: Vec<(String, QrnMeasure)> = Vec::new();
    let mut rows = Vec::new();
    for (ci, c) in cells.iter().enumerate() {
        let r = &results[ci * clips as usize..(ci + 1) * clips as usize];
        let mut sum = QrnMeasure::default();
        for x in r {
            sum.add(&x.m);
        }
        let mut rng = Rng::from_seed(mix(QRN_SEED ^ 0xB007)).fork(c.id);
        let ms: Vec<u64> = r
            .iter()
            .map(|x| (x.audio_s * 1000.0).round() as u64)
            .collect();
        let ci_per_min = |num: Vec<u64>, rng: &mut Rng| {
            let b = bootstrap_ratio_ci(&num, &ms, REPS, rng);
            [b.0 * 60_000.0, b.1 * 60_000.0]
        };
        let junk_ci = ci_per_min(r.iter().map(|x| x.m.junk_chars()).collect(), &mut rng);
        let interf_ci = ci_per_min(r.iter().map(|x| x.m.ch_interf).collect(), &mut rng);
        let ones: Vec<u64> = r.iter().map(|x| x.m.cw_clips).collect();
        let found: Vec<u64> = r.iter().map(|x| x.m.call_cw).collect();
        let call_ci = bootstrap_ratio_ci(&found, &ones, REPS, &mut rng);
        let mut cj = sum.to_json(guard_on);
        cj["id"] = json!(c.id);
        cj["name"] = json!(c.name);
        cj["group"] = json!(group_of(c));
        cj["interferer"] = json!(c.interf.map(|i| i.kind()));
        cj["delta_hz"] = json!(c.delta_hz);
        if let Some(w) = &c.cw {
            cj["cw_snr_db"] = json!(w.snr_db);
            cj["cw_fading"] = json!(fading_name(c));
        }
        cj["junk_chars_per_min_ci"] = json!(junk_ci);
        cj["interf_channels_per_min_ci"] = json!(interf_ci);
        cj["call_recall_ci"] = json!([call_ci.0, call_ci.1]);
        out_cells.push(cj);
        total.add(&sum);
        let bucket = |v: &mut Vec<(String, QrnMeasure)>, key: String, s: &QrnMeasure| {
            if let Some(p) = v.iter().position(|(k, _)| *k == key) {
                v[p].1.add(s);
            } else {
                v.push((key, s.clone()));
            }
        };
        bucket(&mut by_group, group_of(c).to_string(), &sum);
        if let Some(i) = c.interf {
            bucket(&mut by_kind, format!("{}|{}", group_of(c), i.kind()), &sum);
        }
        rows.push(format!(
            "| {} | {:.2} | {:.2} | {:.2} [{:.2}-{:.2}] | {:.2} | {} | {} [{}-{}] | {} |",
            c.name,
            sum.channels as f64 / sum.clips.max(1) as f64,
            sum.per_min(sum.ch_interf),
            sum.per_min(sum.junk_chars()),
            junk_ci[0],
            junk_ci[1],
            sum.per_min(sum.junk_t_run),
            pct(QrnMeasure::ratio(sum.cw_lost, sum.cw_clips)),
            pct(QrnMeasure::ratio(sum.call_cw, sum.cw_clips)),
            pct(Some(call_ci.0)),
            pct(Some(call_ci.1)),
            pct(QrnMeasure::ratio(sum.cw_err, sum.cw_ref)),
        ));
    }
    let audio_total: f64 = results.iter().map(|r| r.audio_s).sum();
    let decode_total: f64 = results.iter().map(|r| r.decode_s).sum();
    let realtime = audio_total / decode_total.max(1e-9);
    let group_json = |v: &[(String, QrnMeasure)]| -> Vec<serde_json::Value> {
        v.iter()
            .map(|(k, m)| {
                let mut j = m.to_json(guard_on);
                j["key"] = json!(k);
                j
            })
            .collect()
    };
    let mut result = json!({
        "suite": a.suite, "decoder": decoder_name, "clips_per_cell": clips,
        "clip_start": a.clip_start, "seed": QRN_SEED, "mode": "multi",
        "max_channels": crate::bench_pileup::MULTI_CHANNELS, "afc_capture": capture,
        "git_commit": git_commit(),
        "definitions": { "src_tol_hz": SRC_TOL_HZ },
        "bootstrap": { "reps": REPS, "level": 0.95, "unit": "clip" },
        "total": total.to_json(guard_on),
        "by_group": group_json(&by_group), "by_group_interferer": group_json(&by_kind),
        "cells": out_cells,
        "realtime_factor": realtime, "wall_s": wall.elapsed().as_secs_f64(),
    });
    if let Some(c) = a.qrn_guard.config()? {
        let cond =
            |x: &cw_engine::QrnCond| json!({"feature": x.feature.name(), "threshold": x.threshold});
        result["qrn_guard"] = json!({
            "horizon_s": c.horizon_s, "first": cond(&c.first),
            "second": c.second.as_ref().map(cond), "all": c.all,
        });
    }
    if let Some(p) = &a.out {
        std::fs::write(p, serde_json::to_string_pretty(&result)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    if let Some(p) = &a.dump_clips {
        let dump: Vec<serde_json::Value> = jobs
            .iter()
            .zip(&results)
            .filter(|(&(ci, _), _)| {
                a.dump_cell
                    .as_ref()
                    .is_none_or(|f| cells[ci].name.contains(f.as_str()))
            })
            .map(|(&(ci, k), r)| {
                let c = &cells[ci];
                json!({
                    "cell": c.name, "group": group_of(c), "clip": a.clip_start + k,
                    "audio_s": r.audio_s, "cw_freq": opt(r.truth.cw_freq),
                    "interf": r.truth.interf.map(|(lo, hi)| json!([lo, hi])),
                    "interferer": c.interf.map(|i| i.kind()),
                    "cw_snr_db": c.cw.as_ref().map(|w| w.snr_db), "cw_fading": fading_name(c),
                    "call": r.truth.cw_call,
                    "channels": r.chans.iter().map(chan_json).collect::<Vec<_>>(),
                })
            })
            .collect();
        std::fs::write(p, serde_json::to_string(&dump)?)
            .with_context(|| format!("writing {}", p.display()))?;
    }
    println!("\n| group | interferer | clips | channels/clip | interf channels/min | junk chars/min | junk T-run chars/min | CW lost % | call recall % | CW CER % |\n|---|---|---:|---:|---:|---:|---:|---:|---:|---:|");
    for (k, m) in &by_kind {
        let (g, i) = k.split_once('|').unwrap_or((k, ""));
        println!(
            "| {g} | {i} | {} | {:.2} | {:.2} | {:.2} | {:.2} | - | - | - |",
            m.clips,
            m.channels as f64 / m.clips.max(1) as f64,
            m.per_min(m.ch_interf),
            m.per_min(m.junk_chars()),
            m.per_min(m.junk_t_run)
        );
    }
    for (g, m) in &by_group {
        println!(
            "| {g} (all) | | {} | {:.2} | {:.2} | {:.2} | {:.2} | {} | {} | {} |",
            m.clips,
            m.channels as f64 / m.clips.max(1) as f64,
            m.per_min(m.ch_interf),
            m.per_min(m.junk_chars()),
            m.per_min(m.junk_t_run),
            pct(QrnMeasure::ratio(m.cw_lost, m.cw_clips)),
            pct(QrnMeasure::ratio(m.call_cw, m.cw_clips)),
            pct(QrnMeasure::ratio(m.cw_err, m.cw_ref)),
        );
    }
    println!(
        "\n| cell | channels/clip | interf ch/min | junk chars/min [95% CI] | junk T-run chars/min | CW lost % | call recall % [95% CI] | CW CER % |\n|---|---:|---:|---:|---:|---:|---:|---:|"
    );
    for r in rows {
        println!("{r}");
    }
    println!("Speed: {realtime:.0}x real time");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::decoder::DecodedChar;

    #[test]
    fn t_runs_ignore_spaces_and_count_runs_of_three() {
        assert_eq!(t_run_chars("TTT"), 3);
        assert_eq!(t_run_chars("T T T E TT A"), 3);
        assert_eq!(t_run_chars("TTTTT AB TTTT"), 9);
        assert_eq!(t_run_chars("TT E TT"), 0);
        assert_eq!(t_run_chars(""), 0);
    }

    fn chan(src: Src, text: &str, first: f64) -> QChan {
        let n = text.chars().filter(|c| *c != ' ').count();
        QChan {
            id: 1,
            src,
            open_freq: 600.0,
            open_s: 0.0,
            close_s: None,
            first_s: first,
            n_chars: n,
            text: text.to_string(),
            t_chars: text.chars().filter(|c| *c == 'T').count(),
            t_run_chars: t_run_chars(text),
            trk_snr: None,
            hz: [(); 3].map(|()| {
                (
                    None,
                    CharFeat {
                        n_chars: n,
                        conf_mean: None,
                        frac_te: None,
                        wpm_cv: None,
                        wpm_mean: None,
                        chars_per_s: 0.0,
                    },
                )
            }),
            hz_extra: Vec::new(),
            muted_s: None,
            qrn_dec: None,
        }
    }

    fn truth(call: Option<&str>) -> QTruth {
        QTruth {
            cw_freq: call.map(|_| 600.0),
            cw_text: "CQ DL1ABC DL1ABC".to_string(),
            cw_call: call.map(str::to_string),
            interf: Some((650.0, 650.0)),
        }
    }

    #[test]
    fn classification_picks_the_nearest_source_within_tolerance() {
        let t = truth(Some("DL1ABC"));
        assert_eq!(classify(604.0, &t), Src::Cw);
        assert_eq!(classify(655.0, &t), Src::Interf);
        assert_eq!(classify(625.0, &t), Src::Noise);
        assert_eq!(classify(614.0, &t), Src::Cw);
        let none = QTruth {
            cw_freq: None,
            cw_text: String::new(),
            cw_call: None,
            interf: Some((600.0, 660.0)),
        };
        assert_eq!(classify(670.0, &none), Src::Interf);
        assert_eq!(classify(700.0, &none), Src::Noise);
    }

    #[test]
    fn measure_counts_junk_lost_stations_and_calls() {
        let t = truth(Some("DL1ABC"));
        let chans = vec![
            chan(Src::Cw, "CQ DL1ABC DL1ABC", 1.0),
            chan(Src::Interf, "TTTTT E TTTTT A", 2.0),
            chan(Src::Noise, "ET", 3.0),
        ];
        let m = measure(&chans, &t, 60.0);
        assert_eq!((m.ch_cw, m.ch_interf, m.ch_noise), (1, 1, 1));
        assert_eq!((m.chars_interf, m.chars_noise, m.junk_chars()), (12, 2, 14));
        assert_eq!((m.junk_t, m.junk_t_run), (11, 10));
        assert_eq!((m.junk_ch8, m.interf_clips, m.junk_clips8), (1, 1, 1));
        assert_eq!((m.cw_clips, m.cw_lost, m.cw_err), (1, 0, 0));
        assert_eq!((m.call_cw, m.call_any), (1, 1));
        assert!((m.per_min(m.ch_interf) - 1.0).abs() < 1e-12);
        // the station never got a channel: lost, everything deleted
        let lost = measure(&chans[1..], &t, 60.0);
        assert_eq!((lost.cw_lost, lost.cw_err, lost.call_cw), (1, 14, 0));
        // no CW in the clip: no station counters
        let free = measure(&chans[1..], &truth(None), 60.0);
        assert_eq!((free.cw_clips, free.cw_lost), (0, 0));
    }

    #[test]
    fn characters_of_a_channel_feed_the_text_features() {
        let mut c = ChanRec {
            id: 1,
            open_freq: 600.0,
            open_s: 10.0,
            close_s: Some(40.0),
            chars: Vec::new(),
            snaps: Vec::new(),
            muted: None,
            qrn_muted: None,
            qrn_dec: None,
        };
        // T = 21, E = 6, A = 2 (SPEC §2)
        for (i, tok) in [21u8, 21, 6, 2].iter().enumerate() {
            c.chars.push(DecodedChar {
                token: *tok,
                time_s: 11.0 + i as f64,
                confidence: 0.5,
                alt_token: 0,
                alt_prob: 0.0,
                line_break: false,
            });
        }
        let f = char_feat(&c, f64::INFINITY);
        assert_eq!(f.n_chars, 4);
        assert!((f.frac_te.unwrap_or(-1.0) - 0.75).abs() < 1e-12);
        assert!((f.conf_mean.unwrap_or(-1.0) - 0.5).abs() < 1e-12);
        assert!((f.chars_per_s - 4.0 / 30.0).abs() < 1e-9);
        // a horizon of 2.5 s keeps two characters
        assert_eq!(char_feat(&c, 2.5).n_chars, 2);
    }

    #[test]
    fn a_classic_clip_runs_and_is_deterministic() {
        let cells = qrn_cells();
        let c = cells
            .iter()
            .find(|c| c.name == "cw-paddle-s+3")
            .expect("cell");
        let a = run_clip(c, 0, &DecoderKind::Classic, None, true).expect("clip");
        let b = run_clip(c, 0, &DecoderKind::Classic, None, true).expect("clip");
        assert_eq!(a.m, b.m);
        assert_eq!(a.m.cw_clips, 1);
        assert!(a.audio_s > 44.0, "{}", a.audio_s);
        assert!(a.m.channels >= 1, "{:?}", a.m);
        // the envelope is captured with the dump flag and not otherwise
        assert!(a.chans.iter().any(|c| c.hz[2].0.is_some()));
        let n = run_clip(c, 0, &DecoderKind::Classic, None, false).expect("clip");
        assert_eq!(n.m, a.m);
        assert!(n.chans.iter().all(|c| c.hz[2].0.is_none()));
    }
}
