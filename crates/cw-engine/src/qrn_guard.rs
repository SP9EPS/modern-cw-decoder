//! Interference guard of `Multi` mode (T31.2, phase 2; SPEC §14, "Strażnik zakłóceń").
//!
//! The detector gives a channel to anything that keys like a signal: a telegraph or a noise
//! burst train on the band is read as text. The guard
//! looks at the channel's own on/off envelope and, once the channel is [`QrnGuardConfig::horizon_s`]
//! old, silences it when the envelope does not look like hand or machine keying. It is causal:
//! the decision uses only the first `horizon_s` seconds after the channel opened (the 4 ms level
//! stream of the channel, [`crate::envelope`], the first [`SKIP_S`] skipped), the characters
//! before the decision stay, a silenced channel keeps decoding (channel management, AFC and
//! everything else are unchanged) but emits no further character, revision or zone warning, and
//! the channel is noted in a log ([`crate::Engine::qrn_guard_muted`]); no new event. The guard is
//! an option, off by default.
//!
//! The rule is one or two conditions on features of the envelope window, joined by AND or OR
//! ([`QrnGuardConfig`]). Features that depend on the level (`contrast`, the track SNR) are not
//! available to it on purpose: a weak interferer would not be caught and a strong station
//! would. Speed-dependent features are normalised by the channel's own speed estimate (the mean
//! of the decoder's WPM over the window).

use crate::envelope::{env_features, EnvFeat, FRAME_S, MIN_WINDOW_S, SKIP_S};
use cw_core::decoder::{chars_to_string, DecodedChar, FeatFrame};
use cw_core::token::SPACE;

/// Shortest and longest decision horizon (seconds of envelope after the skipped start).
pub const QRN_GUARD_MIN_HORIZON_S: f64 = MIN_WINDOW_S;
/// Longest decision horizon (the rule must decide within 15 s of the channel opening).
pub const QRN_GUARD_MAX_HORIZON_S: f64 = 15.0;
/// The speed estimate is sampled once per this many frames (0.512 s, as `bench`'s snapshots).
const WPM_SAMPLE_FRAMES: usize = 128;
/// Most entries kept in the log of silenced channels.
const LOG_CAP: usize = 1024;

/// A feature of the envelope window the rule can use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QrnFeature {
    /// State changes per second of the window (interference when below the threshold).
    CrossRate,
    /// Number of complete high states in the window (interference when below).
    NHigh,
    /// Share of the window above the keying threshold (interference when below).
    Duty,
    /// Longest high state in dits at the channel's speed estimate (interference when above).
    LongestHighDits,
    /// Share of `T` and `E` among the characters emitted so far (interference when above).
    FracTe,
}

impl QrnFeature {
    /// Every feature, in the order of the documentation.
    pub const ALL: [QrnFeature; 5] = [
        QrnFeature::CrossRate,
        QrnFeature::NHigh,
        QrnFeature::Duty,
        QrnFeature::LongestHighDits,
        QrnFeature::FracTe,
    ];

    /// The name used in logs and on the command line.
    pub fn name(self) -> &'static str {
        match self {
            QrnFeature::CrossRate => "cross_rate",
            QrnFeature::NHigh => "n_high",
            QrnFeature::Duty => "duty",
            QrnFeature::LongestHighDits => "longest_high_dits",
            QrnFeature::FracTe => "frac_te",
        }
    }

    /// The feature of this name, if any.
    pub fn from_name(s: &str) -> Option<QrnFeature> {
        QrnFeature::ALL.into_iter().find(|f| f.name() == s)
    }

    /// Whether the channel is flagged by a value *below* the threshold (else *above* it).
    pub fn flags_below(self) -> bool {
        matches!(
            self,
            QrnFeature::CrossRate | QrnFeature::NHigh | QrnFeature::Duty
        )
    }
}

/// One condition of the rule: the feature against a threshold, in the direction of
/// [`QrnFeature::flags_below`] (strict inequality).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QrnCond {
    /// The feature.
    pub feature: QrnFeature,
    /// The threshold.
    pub threshold: f64,
}

impl QrnCond {
    /// Whether `value` meets the condition; a missing or NaN value never does.
    pub fn holds(&self, value: Option<f64>) -> bool {
        match value {
            Some(v) if self.feature.flags_below() => v < self.threshold,
            Some(v) => v > self.threshold,
            None => false,
        }
    }
}

/// Parameters of the guard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QrnGuardConfig {
    /// Seconds of envelope (after the skipped first [`SKIP_S`]) the decision uses, from
    /// [`QRN_GUARD_MIN_HORIZON_S`] to [`QRN_GUARD_MAX_HORIZON_S`].
    pub horizon_s: f64,
    /// The first condition.
    pub first: QrnCond,
    /// The optional second condition.
    pub second: Option<QrnCond>,
    /// With a second condition: both must hold (`true`) or either (`false`).
    pub all: bool,
}

impl Default for QrnGuardConfig {
    /// The values chosen on validation clips:
    /// decide after 8 s of envelope, interference when fewer than 3.25 state changes per second
    /// or a duty cycle below 0.19.
    fn default() -> Self {
        QrnGuardConfig {
            horizon_s: 8.0,
            first: QrnCond {
                feature: QrnFeature::CrossRate,
                threshold: 3.25,
            },
            second: Some(QrnCond {
                feature: QrnFeature::Duty,
                threshold: 0.19,
            }),
            all: false,
        }
    }
}

impl QrnGuardConfig {
    /// The same parameters with the horizon forced into its range (a NaN horizon becomes the
    /// longest one).
    pub fn sanitised(self) -> Self {
        QrnGuardConfig {
            horizon_s: if self.horizon_s.is_finite() {
                self.horizon_s
                    .clamp(QRN_GUARD_MIN_HORIZON_S, QRN_GUARD_MAX_HORIZON_S)
            } else {
                QRN_GUARD_MAX_HORIZON_S
            },
            ..self
        }
    }

    /// Frames of the channel's level stream after which the decision is made.
    fn frames_needed(&self) -> usize {
        ((SKIP_S + self.horizon_s) / FRAME_S).ceil() as usize
    }

    /// Whether the feature values (one per condition) make the rule fire.
    pub fn fires(&self, values: [Option<f64>; 2]) -> bool {
        let a = self.first.holds(values[0]);
        match self.second {
            None => a,
            Some(c) => {
                let b = c.holds(values[1]);
                if self.all {
                    a && b
                } else {
                    a || b
                }
            }
        }
    }
}

/// A channel the guard silenced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QrnMuted {
    /// The silenced channel.
    pub channel: u32,
    /// Stream time of the decision (the channel's text up to then was emitted).
    pub time_s: f64,
    /// The values of the rule's features at the decision (one per condition).
    pub values: [Option<f64>; 2],
}

/// What the guard found out about a channel when it decided (fired or not): all the features, so
/// a rule can be chosen offline from the engine's own numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QrnDecision {
    /// The channel.
    pub channel: u32,
    /// Stream time of the decision.
    pub time_s: f64,
    /// Whether the rule fired (the channel was silenced).
    pub fired: bool,
    /// The values of every feature, in the order of [`QrnFeature::ALL`] (`None` = not defined).
    pub values: [Option<f64>; 5],
    /// Characters (spaces left out) the channel had emitted by then.
    pub chars: u32,
}

/// The value of `f` for the envelope `env`, the speed estimate `wpm` (a dit is `1.2 / wpm` s)
/// and the share of `T`/`E` characters `frac_te`.
pub fn feature_value(
    f: QrnFeature,
    env: &EnvFeat,
    wpm: Option<f64>,
    frac_te: Option<f64>,
) -> Option<f64> {
    match f {
        QrnFeature::CrossRate => Some(env.cross_rate),
        QrnFeature::NHigh => Some(env.n_high as f64),
        QrnFeature::Duty => Some(env.duty),
        QrnFeature::LongestHighDits => wpm
            .filter(|w| *w > 1.0)
            .map(|w| env.longest_high_s * w / 1.2),
        QrnFeature::FracTe => frac_te,
    }
}

/// What the guard collects about one channel until it decides: the level stream, the speed
/// estimate and the characters.
#[derive(Clone, Debug, Default)]
pub struct QrnTrack {
    /// Levels (`4 * frame[1]`) of the frames so far, at most what the decision needs.
    lvl: Vec<f32>,
    frames: usize,
    wpm_sum: f64,
    wpm_n: u32,
    sampled: usize,
    chars: u32,
    te: u32,
    decided: bool,
}

impl QrnTrack {
    /// An empty track for a channel that has just been created.
    pub fn new() -> Self {
        QrnTrack::default()
    }

    /// Whether the decision has been made (the track then collects nothing).
    pub fn is_decided(&self) -> bool {
        self.decided
    }

    /// Takes the frames a channel produced; `cfg` limits how many are kept.
    pub fn push_frames(&mut self, frames: &[FeatFrame], cfg: &QrnGuardConfig) {
        if self.decided {
            return;
        }
        let need = cfg.frames_needed();
        for f in frames {
            if self.lvl.len() < need {
                self.lvl.push(4.0 * f[1]);
            }
        }
        self.frames += frames.len();
    }

    /// Samples the decoder's speed estimate (at most once per 0.512 s of frames).
    pub fn sample_wpm(&mut self, wpm: Option<f32>) {
        if self.decided {
            return;
        }
        let block = self.frames / WPM_SAMPLE_FRAMES;
        if block > self.sampled {
            self.sampled = block;
            if let Some(w) = wpm {
                self.wpm_sum += f64::from(w);
                self.wpm_n += 1;
            }
        }
    }

    /// Counts a character the channel emitted (spaces are left out).
    pub fn count_char(&mut self, ch: &DecodedChar) {
        if self.decided || ch.token == SPACE {
            return;
        }
        self.chars += 1;
        if matches!(chars_to_string(std::slice::from_ref(ch)).trim(), "T" | "E") {
            self.te += 1;
        }
    }

    /// Decides once the stream is long enough and returns the outcome (`channel` and `time_s` of
    /// the result are filled by the caller). Afterwards the track is spent (memory freed) whatever
    /// the answer.
    pub fn decide(&mut self, cfg: &QrnGuardConfig) -> Option<QrnDecision> {
        if self.decided || self.lvl.len() < cfg.frames_needed() {
            return None;
        }
        self.decided = true;
        let wpm = (self.wpm_n > 0).then(|| self.wpm_sum / f64::from(self.wpm_n));
        let frac_te = (self.chars > 0).then(|| f64::from(self.te) / f64::from(self.chars));
        let env = env_features(&self.lvl, wpm, cfg.horizon_s);
        self.lvl = Vec::new();
        let mut values = [None; 5];
        if let Some(env) = &env {
            for (v, f) in values.iter_mut().zip(QrnFeature::ALL) {
                *v = feature_value(f, env, wpm, frac_te);
            }
        }
        let at = |f: QrnFeature| {
            let i = QrnFeature::ALL.iter().position(|x| *x == f).unwrap_or(0);
            values[i]
        };
        let fired = cfg.fires([
            at(cfg.first.feature),
            cfg.second.and_then(|c| at(c.feature)),
        ]);
        Some(QrnDecision {
            channel: 0,
            time_s: 0.0,
            fired,
            values,
            chars: self.chars,
        })
    }
}

/// The guard's state: its parameters and the log of silenced channels.
#[derive(Clone, Debug)]
pub struct QrnGuard {
    cfg: QrnGuardConfig,
    muted: Vec<QrnMuted>,
    decisions: Vec<QrnDecision>,
}

impl QrnGuard {
    /// A guard with `cfg` forced into range.
    pub fn new(cfg: QrnGuardConfig) -> Self {
        QrnGuard {
            cfg: cfg.sanitised(),
            muted: Vec::new(),
            decisions: Vec::new(),
        }
    }

    /// The parameters in force.
    pub fn config(&self) -> QrnGuardConfig {
        self.cfg
    }

    /// The silenced channels, oldest first.
    pub fn muted(&self) -> &[QrnMuted] {
        &self.muted
    }

    /// Every decision taken (fired or not), oldest first; bounded like the log of silenced
    /// channels. For measuring rules offline.
    pub fn decisions(&self) -> &[QrnDecision] {
        &self.decisions
    }

    /// Notes a decision; a rule that fired also silences the channel.
    pub fn record(&mut self, d: QrnDecision) {
        if self.decisions.len() >= LOG_CAP {
            self.decisions.remove(0);
        }
        self.decisions.push(d);
        if d.fired {
            let at = |f: QrnFeature| {
                let i = QrnFeature::ALL.iter().position(|x| *x == f).unwrap_or(0);
                d.values[i]
            };
            self.mute(QrnMuted {
                channel: d.channel,
                time_s: d.time_s,
                values: [
                    at(self.cfg.first.feature),
                    self.cfg.second.and_then(|c| at(c.feature)),
                ],
            });
        }
    }

    /// Whether the channel was silenced.
    pub fn is_muted(&self, channel: u32) -> bool {
        self.muted.iter().any(|m| m.channel == channel)
    }

    /// Silences a channel and notes it (the oldest entry goes when the log is full: channel ids
    /// never repeat and at most a few channels live at once).
    pub fn mute(&mut self, m: QrnMuted) {
        if self.muted.len() >= LOG_CAP {
            self.muted.remove(0);
        }
        self.muted.push(m);
    }

    /// Forgets the logs (a new start of the stream).
    pub fn reset(&mut self) {
        self.muted.clear();
        self.decisions.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::consts::N_FEAT;

    fn frame(level: f32) -> FeatFrame {
        let mut f = [0.0f32; N_FEAT];
        f[1] = level / 4.0;
        f
    }

    /// Frames of `secs` seconds: `on_ms` windows at `hi`, the rest at `lo`.
    fn frames(secs: f64, on_ms: &[(f64, f64)]) -> Vec<FeatFrame> {
        (0..(secs / FRAME_S) as usize)
            .map(|i| {
                let t = i as f64 * FRAME_S * 1000.0;
                frame(if on_ms.iter().any(|&(a, b)| t >= a && t < b) {
                    9.0
                } else {
                    0.5
                })
            })
            .collect()
    }

    fn cfg(first: QrnCond, second: Option<QrnCond>, all: bool) -> QrnGuardConfig {
        QrnGuardConfig {
            horizon_s: 10.0,
            first,
            second,
            all,
        }
    }

    fn cond(feature: QrnFeature, threshold: f64) -> QrnCond {
        QrnCond { feature, threshold }
    }

    /// Keyed like hand sending: dits and dahs at 60 ms.
    fn keyed() -> Vec<FeatFrame> {
        let mut on = Vec::new();
        let mut t = 2500.0;
        while t < 11000.0 {
            for (len, gap) in [(1.0, 1.0), (3.0, 1.0), (1.0, 3.0)] {
                on.push((t, t + len * 60.0));
                t += (len + gap) * 60.0;
            }
        }
        frames(13.0, &on)
    }

    /// Telegraph-like: a 20 ms burst every 300 ms.
    fn bursts() -> Vec<FeatFrame> {
        let on: Vec<(f64, f64)> = (0..40)
            .map(|k| (2500.0 + 300.0 * f64::from(k), 2520.0 + 300.0 * f64::from(k)))
            .collect();
        frames(13.0, &on)
    }

    fn run(c: &QrnGuardConfig, fr: &[FeatFrame]) -> Option<[Option<f64>; 2]> {
        let mut t = QrnTrack::new();
        for ch in fr.chunks(8) {
            t.push_frames(ch, c);
            t.sample_wpm(Some(20.0));
            if let Some(d) = t.decide(c) {
                assert!(t.is_decided());
                return d.fired.then(|| {
                    [
                        d.values[QrnFeature::ALL
                            .iter()
                            .position(|f| *f == c.first.feature)
                            .unwrap_or(0)],
                        None,
                    ]
                });
            }
        }
        None
    }

    #[test]
    fn feature_names_and_directions_round_trip() {
        for f in QrnFeature::ALL {
            assert_eq!(QrnFeature::from_name(f.name()), Some(f));
        }
        assert_eq!(QrnFeature::from_name("contrast"), None);
        assert!(QrnFeature::Duty.flags_below() && !QrnFeature::FracTe.flags_below());
        let c = cond(QrnFeature::Duty, 0.3);
        assert!(c.holds(Some(0.2)) && !c.holds(Some(0.3)) && !c.holds(None));
        assert!(!c.holds(Some(f64::NAN)));
        let c = cond(QrnFeature::FracTe, 0.3);
        assert!(c.holds(Some(0.4)) && !c.holds(Some(0.2)));
    }

    #[test]
    fn rules_combine_with_and_or() {
        let a = cond(QrnFeature::Duty, 0.3);
        let b = cond(QrnFeature::FracTe, 0.3);
        let and = cfg(a, Some(b), true);
        let or = cfg(a, Some(b), false);
        let one = cfg(a, None, true);
        assert!(and.fires([Some(0.1), Some(0.5)]) && !and.fires([Some(0.1), Some(0.1)]));
        assert!(or.fires([Some(0.1), Some(0.1)]) && !or.fires([Some(0.6), Some(0.1)]));
        assert!(one.fires([Some(0.1), None]) && !one.fires([None, Some(0.9)]));
    }

    #[test]
    fn config_is_forced_into_range() {
        let with = |h: f64| QrnGuardConfig {
            horizon_s: h,
            ..QrnGuardConfig::default()
        };
        assert_eq!(with(100.0).sanitised().horizon_s, QRN_GUARD_MAX_HORIZON_S);
        assert_eq!(with(1.0).sanitised().horizon_s, QRN_GUARD_MIN_HORIZON_S);
        assert_eq!(
            with(f64::NAN).sanitised().horizon_s,
            QRN_GUARD_MAX_HORIZON_S
        );
        assert_eq!(with(9.0).sanitised().horizon_s, 9.0);
    }

    #[test]
    fn bursts_are_flagged_and_keying_is_not() {
        let c = cfg(cond(QrnFeature::Duty, 0.3), None, true);
        let v = run(&c, &bursts()).expect("flagged");
        assert!(v[0].is_some_and(|d| d < 0.15), "{v:?}");
        assert!(run(&c, &keyed()).is_none());
        let c = cfg(cond(QrnFeature::CrossRate, 8.0), None, true);
        assert!(run(&c, &bursts()).is_some());
        assert!(run(&c, &keyed()).is_none());
    }

    #[test]
    fn the_decision_waits_for_the_horizon() {
        let c = cfg(cond(QrnFeature::Duty, 0.3), None, true);
        let mut t = QrnTrack::new();
        let fr = bursts();
        // up to 11.9 s: not yet (2 s skipped + 10 s horizon)
        for ch in fr[..2975].chunks(8) {
            t.push_frames(ch, &c);
            assert!(t.decide(&c).is_none());
        }
        assert!(!t.is_decided());
        t.push_frames(&fr[2975..3000], &c);
        assert!(t.decide(&c).is_some_and(|d| d.fired));
        // spent: nothing more
        assert!(t.decide(&c).is_none());
    }

    #[test]
    fn longest_high_state_is_normalised_by_speed() {
        // one 0.6 s high state: 3 dits at 60 WPM... 0.6 s = 8.3 dits at 60 WPM? a dit is
        // 1.2/wpm: at 20 WPM 60 ms -> 10 dits, at 5 WPM 240 ms -> 2.5 dits
        let mut on: Vec<(f64, f64)> = (0..30)
            .map(|k| (2500.0 + 300.0 * f64::from(k), 2560.0 + 300.0 * f64::from(k)))
            .collect();
        on.push((10500.0, 11100.0));
        let fr = frames(13.0, &on);
        let c = cfg(cond(QrnFeature::LongestHighDits, 6.0), None, true);
        let mut fast = QrnTrack::new();
        let mut slow = QrnTrack::new();
        for ch in fr.chunks(8) {
            for (t, w) in [(&mut fast, 20.0f32), (&mut slow, 5.0f32)] {
                t.push_frames(ch, &c);
                t.sample_wpm(Some(w));
            }
        }
        assert!(
            fast.decide(&c).is_some_and(|d| d.fired),
            "10 dits at 20 WPM"
        );
        assert!(
            slow.decide(&c).is_some_and(|d| !d.fired),
            "2.5 dits at 5 WPM"
        );
        // without a speed estimate the feature is missing and never fires
        let mut none = QrnTrack::new();
        none.push_frames(&fr, &c);
        let d = none.decide(&c).expect("decided");
        assert!(!d.fired && d.values[3].is_none() && d.values[0].is_some());
    }

    #[test]
    fn characters_give_the_te_share() {
        use cw_core::token::encode;
        let mk = |s: &str| {
            let t = encode(s).expect("tokens");
            DecodedChar::new(t[0], 0.0, 1.0)
        };
        let c = cfg(cond(QrnFeature::FracTe, 0.5), None, true);
        let mut t = QrnTrack::new();
        for s in ["T", "E", "T", "A"] {
            t.count_char(&mk(s));
        }
        t.push_frames(&bursts(), &c);
        let d = t.decide(&c).expect("decided");
        assert!(d.fired && d.chars == 4, "3 of 4 are T or E");
        assert!((d.values[4].unwrap_or(0.0) - 0.75).abs() < 1e-9);
    }

    #[test]
    fn the_log_marks_and_forgets_channels() {
        let cfg = cfg(cond(QrnFeature::CrossRate, 4.0), None, true);
        let mut g = QrnGuard::new(cfg);
        assert!(!g.is_muted(3));
        g.mute(QrnMuted {
            channel: 3,
            time_s: 17.0,
            values: [Some(1.0), None],
        });
        assert!(g.is_muted(3) && !g.is_muted(4));
        assert_eq!(g.muted().len(), 1);
        for i in 10..(10 + LOG_CAP as u32 + 5) {
            g.mute(QrnMuted {
                channel: i,
                time_s: 0.0,
                values: [None, None],
            });
        }
        assert_eq!(g.muted().len(), LOG_CAP);
        assert!(!g.is_muted(3), "the oldest entries went");
        g.record(QrnDecision {
            channel: 5099,
            time_s: 5.0,
            fired: true,
            values: [Some(1.0), None, Some(0.1), None, None],
            chars: 3,
        });
        g.record(QrnDecision {
            channel: 5098,
            time_s: 5.0,
            fired: false,
            values: [None; 5],
            chars: 0,
        });
        assert!(g.is_muted(5099) && !g.is_muted(5098));
        assert_eq!(g.decisions().len(), 2);
        assert_eq!(
            g.muted().last().map(|m| m.values),
            Some([Some(1.0), None]),
            "the rule is cross_rate alone"
        );
        g.reset();
        assert!(g.muted().is_empty() && g.decisions().is_empty());
        assert_eq!(g.config(), cfg);
    }
}
