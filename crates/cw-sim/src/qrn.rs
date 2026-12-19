//! The `qrn-v1` suite (T31.2, phase 1): narrowband interference that is not keying.
//!
//! On real recordings narrowband interference gets a detector track and the models write long
//! runs of `T` (measurement on real recordings): an on/off envelope with a duty cycle of
//! 8-11 %, about 4.5 threshold crossings per second, a median state length of 17-28 ms and the
//! occasional very long high state. The suite measures how often the multi-channel decoder opens
//! channels on such sources and writes junk, and (the other side of the gate) whether real CW at
//! low SNR, with fading, hand keying with a large jitter, very slow or very fast keying and
//! chirp/drift is still read (SPEC §15.13). Every clip lasts about 48 s (5 s of noise,
//! at least 40 s of content, 3 s of silence).
//!
//! Cell groups: `Interf` (a source and noise, no CW at all), `Near` (a CW station and a
//! telegraph interferer `delta` Hz away), `Control` (the same CW station without interference)
//! and `Cw` (one CW station in a hard condition). The interferers are synthesised here and added
//! to the rendered clip (the scenario format is not extended); the clip is then brought to
//! -20 dBFS RMS as every suite is. Own seed family ([`QRN_SEED`]). **FROZEN**
//! (`crates/cw-sim/tests/frozen.rs`): a changed cell, seed rule or generator means a new suite
//! with a new name. Every number below is *(preliminary)* until it is decided.

use crate::dist::sample_fist;
use crate::fading::Fading;
use crate::keying::{Fist, FistKind};
use crate::leak::{leak_text, LeakStyle};
use crate::noise::{add_qrn, awgn_sigma, Qrn};
use crate::render::{render, PRIMARY_AMPLITUDE};
use crate::rx::{apply_rx, RxFilter, RxParams};
use crate::scenario::{Labels, Scenario, Station};
use crate::textgen::gen_callsign;
use crate::tx::TxParams;
use cw_core::rng::{mix, Rng};
use std::f64::consts::PI;

/// Seed base of the suite (own family; `leak-v1` has `20_261_137`).
pub const QRN_SEED: u64 = 20_261_138;

/// Default number of clips per cell.
pub const QRN_CLIPS: u32 = 40;

/// Silence (noise) before the content (the detector is warm when it starts).
pub const QRN_LEAD_IN_S: f64 = 5.0;

/// Nominal keyed length of the CW text, at least (a hand fist with short gaps keys it in a little
/// less: the clips last 44-48 s or more); also the length of the content of an
/// interference-only clip.
pub const QRN_CONTENT_S: f64 = 40.0;

/// Silence after the content.
pub const QRN_LEAD_OUT_S: f64 = 3.0;

/// Range of the tone of the CW station and of the interferer in an interference-only clip.
pub const QRN_FREQ_HZ: (f64, f64) = (550.0, 750.0);

/// The interferer of a `Near` cell stays inside this range (the side is flipped when it would not).
pub const QRN_NEAR_RANGE_HZ: (f64, f64) = (350.0, 1000.0);

/// Median length of a high state (a pulse) of the telegraph interferer in ms.
pub const QRN_TG_HIGH_MEDIAN_MS: f64 = 25.0;

/// Standard deviation of the logarithm of that length (log-normal).
pub const QRN_TG_HIGH_SIGMA: f64 = 0.8;

/// The pulses come in episodes of a geometric number of pulses (mean [`QRN_TG_PULSES_MEAN`], at
/// least 1) separated by short gaps (log-normal, median [`QRN_TG_IN_GAP_MEDIAN_MS`] ms, sigma
/// [`QRN_TG_IN_GAP_SIGMA`]); the gap between episodes is exponential with the mean that gives the
/// duty cycle. With 10 % duty this makes about 5.8 state changes per second and a median state
/// length of 25-35 ms, as measured on the real tracks (4.5 per second, 17-28 ms).
pub const QRN_TG_PULSES_MEAN: f64 = 3.0;
/// Median gap inside an episode in ms.
pub const QRN_TG_IN_GAP_MEDIAN_MS: f64 = 20.0;
/// Standard deviation of the logarithm of that gap.
pub const QRN_TG_IN_GAP_SIGMA: f64 = 0.6;

/// Rise and fall time of the telegraph interferer's gate in ms.
pub const QRN_TG_RAMP_MS: f64 = 3.0;

/// Probability that a clip has one long high state of the telegraph interferer (outside the duty
/// cycle, which counts the short states only).
pub const QRN_TG_LONG_P: f64 = 0.5;

/// Range of the length of that long high state in seconds.
pub const QRN_TG_LONG_S: (f64, f64) = (2.0, 6.0);

/// Range of the flutter frequency (amplitude modulation of the carrier) in Hz.
pub const QRN_FLUTTER_HZ: (f64, f64) = (3.0, 12.0);

/// Span of the sweeping birdie in Hz and the period of its sawtooth in s.
pub const QRN_SWEEP_SPAN_HZ: f64 = 60.0;
/// Period of the sweep sawtooth in s.
pub const QRN_SWEEP_PERIOD_S: f64 = 8.0;

/// Width of the receiver filter the impulses go through, in Hz.
pub const QRN_RX_WIDTH_HZ: f64 = 250.0;

/// Range of the speed of the CW station when a cell does not fix it (hand keying, `Near`).
pub const QRN_CW_WPM: (f64, f64) = (18.0, 26.0);

/// Chirp at key-down of the `drift` cell in Hz and its decay constant in ms.
pub const QRN_CHIRP_HZ: f64 = 10.0;
/// Decay constant of that chirp in ms.
pub const QRN_CHIRP_TAU_MS: f64 = 10.0;
/// Linear drift of the `drift` cell in Hz/s (the sign is drawn per clip).
pub const QRN_DRIFT_HZ_PER_S: f64 = 0.3;

/// Relative jitter of the marks and the gaps of the `jit` cells (large; `Straight` of
/// `sample_fist` has 0.1-0.25 and 0.1-0.3).
pub const QRN_JITTER: (f64, f64) = (0.30, 0.40);

/// A source of narrowband interference.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum QrnInterf {
    /// A carrier gated by a random telegraph process: episodes of short log-normal pulses (see
    /// [`QRN_TG_PULSES_MEAN`]), exponential gaps between episodes with the mean that gives `duty`,
    /// and (in half of the clips) one long high state.
    Telegraph {
        /// Share of the time the gate is open (short states only).
        duty: f64,
        /// Level when open, dB above the noise in the SPEC §5 sense (2500 Hz band).
        level_db: f64,
    },
    /// A steady carrier with amplitude modulation (flutter).
    Flutter {
        /// Modulation depth 0-1.
        depth: f64,
        /// Peak level in dB (as above).
        level_db: f64,
    },
    /// A carrier that sweeps [`QRN_SWEEP_SPAN_HZ`] in [`QRN_SWEEP_PERIOD_S`] and starts again.
    Sweep {
        /// Level in dB (as above).
        level_db: f64,
    },
    /// Single-sample impulses (`Qrn::Impulses`) through a receiver filter of [`QRN_RX_WIDTH_HZ`].
    Impulses {
        /// Mean rate per second.
        rate_hz: f64,
        /// Level relative to the noise sigma in dB (`Qrn::Impulses::level_db`).
        level_db: f64,
    },
    /// Noise bursts of 20-50 ms (`Qrn::Crashes`) through the same filter.
    Crashes {
        /// Mean rate per second.
        rate_hz: f64,
        /// Level relative to the noise sigma in dB.
        level_db: f64,
    },
}

impl QrnInterf {
    /// Short kind name in tables and JSON.
    pub fn kind(&self) -> &'static str {
        match self {
            QrnInterf::Telegraph { .. } => "telegraph",
            QrnInterf::Flutter { .. } => "flutter",
            QrnInterf::Sweep { .. } => "sweep",
            QrnInterf::Impulses { .. } => "impulses",
            QrnInterf::Crashes { .. } => "crashes",
        }
    }
}

/// What a cell contains.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QrnGroup {
    /// An interference source and noise; no CW.
    Interf,
    /// A CW station and a telegraph interferer `delta_hz` away.
    Near,
    /// The CW station of a `Near` cell without the interferer.
    Control,
    /// One CW station in a hard condition (the "must not reject" side).
    Cw,
}

impl QrnGroup {
    /// Name in JSON.
    pub fn name(self) -> &'static str {
        match self {
            QrnGroup::Interf => "interf",
            QrnGroup::Near => "near",
            QrnGroup::Control => "control",
            QrnGroup::Cw => "cw",
        }
    }
}

/// Keying of the CW station.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QrnKey {
    /// Computer keying, nominal timing.
    Machine,
    /// A paddle fist (`sample_fist`, `char_gap >= 2.5`).
    Paddle,
    /// A straight key with a large jitter ([`QRN_JITTER`]).
    Jitter,
}

/// The CW station of a cell.
#[derive(Clone, Debug, PartialEq)]
pub struct QrnCw {
    /// SNR in dB (2500 Hz band, SPEC §5).
    pub snr_db: f64,
    /// Keying.
    pub key: QrnKey,
    /// Speed; 0 = drawn per clip from [`QRN_CW_WPM`].
    pub wpm: f64,
    /// Fading of the station.
    pub fading: Fading,
    /// Chirp and drift of the transmitter.
    pub drift: bool,
}

/// One cell of the suite.
#[derive(Clone, Debug, PartialEq)]
pub struct QrnCell {
    /// Stable identity (never the position in the table).
    pub id: u64,
    /// Name in tables and JSON.
    pub name: String,
    /// Group.
    pub group: QrnGroup,
    /// The interferer (`Interf`, `Near`).
    pub interf: Option<QrnInterf>,
    /// Distance of the interferer from the CW station in Hz (`Near`), else 0.
    pub delta_hz: f64,
    /// The CW station (`Near`, `Control`, `Cw`).
    pub cw: Option<QrnCw>,
}

/// All cells in suite order (50): 20 `Interf` (telegraph duty 5/10/15 % x level +10/+20/+30 dB,
/// flutter depth 50/100 % x +20/+30 dB, sweep +20/+30 dB, impulses 3/10 per s x +25/+35 dB,
/// crashes), 6 `Near` (telegraph 10 %, +20 dB; delta 50/100/300 Hz; CW +5/+15 dB, paddle), 2
/// `Control` (the same CW), 22 `Cw` (machine at -6 and 0 dB, paddle at -14/-10/-6/-3/0/+3 dB; Rayleigh 0.2 and 1 Hz at
/// 0 and +10 dB, Rician K = 3 dB at 0 dB, deep sine fading at 0 and +10 dB; straight key with
/// jitter at 16 and 22 WPM; 10 and 12 WPM; 40 and 45 WPM; chirp and drift).
pub fn qrn_cells() -> Vec<QrnCell> {
    let mut v: Vec<QrnCell> = Vec::new();
    let mut add = |name: String, group, interf, delta_hz, cw| {
        let id = v.len() as u64 + 1;
        v.push(QrnCell {
            id,
            name,
            group,
            interf,
            delta_hz,
            cw,
        });
    };
    for duty in [0.05, 0.10, 0.15] {
        for level_db in [10.0, 20.0, 30.0] {
            add(
                format!("tg-d{:.0}-l{level_db:+.0}", duty * 100.0),
                QrnGroup::Interf,
                Some(QrnInterf::Telegraph { duty, level_db }),
                0.0,
                None,
            );
        }
    }
    for depth in [0.5, 1.0] {
        for level_db in [20.0, 30.0] {
            add(
                format!("flutter-m{:.0}-l{level_db:+.0}", depth * 100.0),
                QrnGroup::Interf,
                Some(QrnInterf::Flutter { depth, level_db }),
                0.0,
                None,
            );
        }
    }
    for level_db in [20.0, 30.0] {
        add(
            format!("sweep-l{level_db:+.0}"),
            QrnGroup::Interf,
            Some(QrnInterf::Sweep { level_db }),
            0.0,
            None,
        );
    }
    for rate_hz in [3.0, 10.0] {
        for level_db in [25.0, 35.0] {
            add(
                format!("impulses-r{rate_hz:.0}-l{level_db:+.0}"),
                QrnGroup::Interf,
                Some(QrnInterf::Impulses { rate_hz, level_db }),
                0.0,
                None,
            );
        }
    }
    add(
        "crashes-r1-l+10".to_string(),
        QrnGroup::Interf,
        Some(QrnInterf::Crashes {
            rate_hz: 1.0,
            level_db: 10.0,
        }),
        0.0,
        None,
    );
    let cw = |snr_db, key, wpm, fading, drift| QrnCw {
        snr_db,
        key,
        wpm,
        fading,
        drift,
    };
    let tg = QrnInterf::Telegraph {
        duty: 0.10,
        level_db: 20.0,
    };
    for snr in [5.0, 15.0] {
        for delta in [50.0, 100.0, 300.0] {
            add(
                format!("near-d{delta:.0}-cw{snr:+.0}"),
                QrnGroup::Near,
                Some(tg),
                delta,
                Some(cw(snr, QrnKey::Paddle, 0.0, Fading::None, false)),
            );
        }
    }
    for snr in [5.0, 15.0] {
        add(
            format!("control-cw{snr:+.0}"),
            QrnGroup::Control,
            None,
            0.0,
            Some(cw(snr, QrnKey::Paddle, 0.0, Fading::None, false)),
        );
    }
    for (key, kname, snrs) in [
        (QrnKey::Machine, "machine", &[-6.0, 0.0][..]),
        (
            QrnKey::Paddle,
            "paddle",
            &[-14.0, -10.0, -6.0, -3.0, 0.0, 3.0][..],
        ),
    ] {
        for &snr in snrs {
            let wpm = if key == QrnKey::Machine { 22.0 } else { 0.0 };
            add(
                format!("cw-{kname}-s{snr:+.0}"),
                QrnGroup::Cw,
                None,
                0.0,
                Some(cw(snr, key, wpm, Fading::None, false)),
            );
        }
    }
    let ray = |d| Fading::Rayleigh { doppler_hz: d };
    for (d, snr) in [(0.2, 0.0), (0.2, 10.0), (1.0, 0.0), (1.0, 10.0)] {
        add(
            format!("cw-ray{d:.1}-s{snr:+.0}"),
            QrnGroup::Cw,
            None,
            0.0,
            Some(cw(snr, QrnKey::Paddle, 0.0, ray(d), false)),
        );
    }
    add(
        "cw-rice3-s+0".to_string(),
        QrnGroup::Cw,
        None,
        0.0,
        Some(cw(
            0.0,
            QrnKey::Paddle,
            0.0,
            Fading::Rician {
                k_db: 3.0,
                doppler_hz: 0.3,
            },
            false,
        )),
    );
    for snr in [0.0, 10.0] {
        add(
            format!("cw-sine25-s{snr:+.0}"),
            QrnGroup::Cw,
            None,
            0.0,
            Some(cw(
                snr,
                QrnKey::Paddle,
                0.0,
                Fading::Sine {
                    depth_db: 25.0,
                    period_s: 6.0,
                    phase: 0.0,
                },
                false,
            )),
        );
    }
    for wpm in [16.0, 22.0] {
        add(
            format!("cw-jitter-{wpm:.0}wpm-s+5"),
            QrnGroup::Cw,
            None,
            0.0,
            Some(cw(5.0, QrnKey::Jitter, wpm, Fading::None, false)),
        );
    }
    for wpm in [10.0, 12.0] {
        add(
            format!("cw-slow-{wpm:.0}wpm-s+5"),
            QrnGroup::Cw,
            None,
            0.0,
            Some(cw(5.0, QrnKey::Machine, wpm, Fading::None, false)),
        );
    }
    for wpm in [40.0, 45.0] {
        add(
            format!("cw-fast-{wpm:.0}wpm-s+10"),
            QrnGroup::Cw,
            None,
            0.0,
            Some(cw(10.0, QrnKey::Machine, wpm, Fading::None, false)),
        );
    }
    add(
        "cw-drift-s+5".to_string(),
        QrnGroup::Cw,
        None,
        0.0,
        Some(cw(5.0, QrnKey::Paddle, 0.0, Fading::None, true)),
    );
    v
}

/// One interferer of a clip with everything drawn for it.
#[derive(Clone, Debug, PartialEq)]
pub struct QrnSource {
    /// What it is.
    pub interf: QrnInterf,
    /// Carrier frequency in Hz (start frequency of a sweep; the receiver filter's centre for
    /// impulses and crashes).
    pub freq_hz: f64,
    /// Sweep direction (+1 or -1); 0 for the other kinds.
    pub sweep_dir: f64,
    /// Flutter frequency in Hz; 0 for the other kinds.
    pub flutter_hz: f64,
    /// Start and length of the long high state of a telegraph interferer in seconds; `None`
    /// without one.
    pub long_state: Option<(f64, f64)>,
}

impl QrnSource {
    /// Lowest and highest frequency the source occupies in Hz (a sweep covers its span).
    pub fn freq_range_hz(&self) -> (f64, f64) {
        let f = self.freq_hz;
        match self.interf {
            QrnInterf::Sweep { .. } if self.sweep_dir >= 0.0 => (f, f + QRN_SWEEP_SPAN_HZ),
            QrnInterf::Sweep { .. } => (f - QRN_SWEEP_SPAN_HZ, f),
            _ => (f, f),
        }
    }
}

/// A clip before rendering.
#[derive(Clone, Debug, PartialEq)]
pub struct QrnScene {
    /// The CW station and the noise (`primary.text` is empty without CW); its `rx` does nothing.
    pub scenario: Scenario,
    /// The interferers (none or one).
    pub sources: Vec<QrnSource>,
    /// Receiver processing applied after the interferers are added.
    pub rx: RxParams,
    /// The CW station's callsign, `None` without CW.
    pub callsign: Option<String>,
}

fn cw_station(cw: &QrnCw, freq_hz: f64, rng: &mut Rng) -> (Station, String) {
    let wpm = if cw.wpm > 0.0 {
        cw.wpm
    } else {
        rng.range(QRN_CW_WPM.0, QRN_CW_WPM.1)
    };
    let call = gen_callsign(rng);
    let fist = match cw.key {
        QrnKey::Machine => Fist::machine(wpm),
        QrnKey::Paddle => {
            let mut f = sample_fist(FistKind::Paddle, wpm, rng);
            f.char_gap = f.char_gap.max(2.5);
            f
        }
        QrnKey::Jitter => {
            let mut f = sample_fist(FistKind::Straight, wpm, rng);
            f.char_gap = f.char_gap.max(2.5);
            f.jitter_mark = rng.range(QRN_JITTER.0, QRN_JITTER.1);
            f.jitter_gap = rng.range(QRN_JITTER.0, QRN_JITTER.1);
            f
        }
    };
    let text = leak_text(&call, LeakStyle::Strong, wpm, QRN_CONTENT_S, rng);
    let mut tx = TxParams::clean(freq_hz);
    if cw.drift {
        tx.chirp_hz = QRN_CHIRP_HZ;
        tx.chirp_tau_ms = QRN_CHIRP_TAU_MS;
        let sign = if rng.bool(0.5) { 1.0 } else { -1.0 };
        tx.drift_hz_per_s = sign * QRN_DRIFT_HZ_PER_S;
    }
    (
        Station {
            text,
            fist,
            tx,
            fading: cw.fading.clone(),
        },
        call,
    )
}

fn draw_source(interf: QrnInterf, freq_hz: f64, rng: &mut Rng) -> QrnSource {
    let mut s = QrnSource {
        interf,
        freq_hz,
        sweep_dir: 0.0,
        flutter_hz: 0.0,
        long_state: None,
    };
    match interf {
        QrnInterf::Telegraph { .. } => {
            if rng.bool(QRN_TG_LONG_P) {
                let len = rng.range(QRN_TG_LONG_S.0, QRN_TG_LONG_S.1);
                let start = rng.range(QRN_LEAD_IN_S, QRN_LEAD_IN_S + QRN_CONTENT_S - len);
                s.long_state = Some((start, len));
            }
        }
        QrnInterf::Flutter { .. } => s.flutter_hz = rng.range(QRN_FLUTTER_HZ.0, QRN_FLUTTER_HZ.1),
        QrnInterf::Sweep { .. } => s.sweep_dir = if rng.bool(0.5) { 1.0 } else { -1.0 },
        QrnInterf::Impulses { .. } | QrnInterf::Crashes { .. } => {}
    }
    s
}

/// Scene of clip `clip` of `cell`. Deterministic; the seed comes from `QRN_SEED`, the cell's `id`
/// and the clip index only. Draw order (stream `fork(1138)`): the CW tone (cells with CW) or the
/// interferer's frequency (`Interf`); for CW cells the speed (if not fixed), callsign, fist
/// (paddle: `sample_fist`; jitter: `sample_fist` then the two jitters), text, the sign of the drift
/// (`drift` cell); for `Near` the side of the interferer (`bool(0.5)`, flipped when outside
/// [`QRN_NEAR_RANGE_HZ`]); then the interferer's own draws (long state: `bool`, length, start; flutter
/// frequency; sweep direction). Noise level: the CW SNR, or 0 dB without CW.
pub fn qrn_scene(cell: &QrnCell, clip: u32) -> QrnScene {
    let s = mix(mix(mix(QRN_SEED) ^ cell.id) ^ u64::from(clip));
    let mut rng = Rng::from_seed(s).fork(1138);
    let mut scenario = Scenario {
        seed: s,
        lead_in_s: QRN_LEAD_IN_S,
        lead_out_s: QRN_LEAD_OUT_S,
        min_content_s: 0.0,
        primary: Station {
            text: String::new(),
            fist: Fist::machine(20.0),
            tx: TxParams::clean(600.0),
            fading: Fading::None,
        },
        callsigns: Vec::new(),
        snr_db: 0.0,
        qrm: Vec::new(),
        qrn: Vec::new(),
        carriers: Vec::new(),
        rx: RxParams::default(),
        tune_err_hz: 0.0,
        noise: Default::default(),
    };
    let mut rx = RxParams::normalized();
    let mut callsign = None;
    let mut cw_freq = None;
    if let Some(cw) = &cell.cw {
        let f = rng.range(QRN_FREQ_HZ.0, QRN_FREQ_HZ.1);
        let (st, call) = cw_station(cw, f, &mut rng);
        scenario.primary = st;
        scenario.snr_db = cw.snr_db;
        scenario.callsigns = vec![call.clone()];
        callsign = Some(call);
        cw_freq = Some(f);
    } else {
        scenario.min_content_s = QRN_CONTENT_S;
    }
    let mut sources = Vec::new();
    if let Some(interf) = cell.interf {
        let f = match cw_freq {
            Some(f) => {
                let mut sign = if rng.bool(0.5) { 1.0 } else { -1.0 };
                let g = f + sign * cell.delta_hz;
                if g < QRN_NEAR_RANGE_HZ.0 || g > QRN_NEAR_RANGE_HZ.1 {
                    sign = -sign;
                }
                f + sign * cell.delta_hz
            }
            None => rng.range(QRN_FREQ_HZ.0, QRN_FREQ_HZ.1),
        };
        let src = draw_source(interf, f, &mut rng);
        if matches!(
            interf,
            QrnInterf::Impulses { .. } | QrnInterf::Crashes { .. }
        ) {
            rx.filter = Some(RxFilter {
                center_hz: f,
                width_hz: QRN_RX_WIDTH_HZ,
            });
        }
        sources.push(src);
    }
    QrnScene {
        scenario,
        sources,
        rx,
        callsign,
    }
}

/// Smooth 0..1 step of `u` in 0..1.
fn up(u: f64) -> f64 {
    if u <= 0.0 {
        0.0
    } else if u >= 1.0 {
        1.0
    } else {
        0.5 - 0.5 * (PI * u).cos()
    }
}

/// Gate of the telegraph interferer for samples `0..n`: 0..1, open intervals from the process.
fn telegraph_gate(n: usize, duty: f64, long_state: Option<(f64, f64)>, rng: &mut Rng) -> Vec<f32> {
    const FS: f64 = 8000.0;
    let dur = n as f64 / FS;
    let median = QRN_TG_HIGH_MEDIAN_MS / 1000.0;
    let mean_high = median * (QRN_TG_HIGH_SIGMA * QRN_TG_HIGH_SIGMA / 2.0).exp();
    let in_gap_median = QRN_TG_IN_GAP_MEDIAN_MS / 1000.0;
    let mean_in_gap = in_gap_median * (QRN_TG_IN_GAP_SIGMA * QRN_TG_IN_GAP_SIGMA / 2.0).exp();
    let k = QRN_TG_PULSES_MEAN;
    let on_per_episode = k * mean_high;
    let span_per_episode = on_per_episode + (k - 1.0) * mean_in_gap;
    let mean_low = (on_per_episode / duty - span_per_episode).max(0.05);
    let mut ivs: Vec<(f64, f64)> = Vec::new();
    let mut t = rng.exp(1.0 / mean_low);
    while t < dur {
        loop {
            let high = median * (QRN_TG_HIGH_SIGMA * rng.normal()).exp();
            ivs.push((t, t + high));
            t += high;
            if !rng.bool(1.0 - 1.0 / k) {
                break;
            }
            t += in_gap_median * (QRN_TG_IN_GAP_SIGMA * rng.normal()).exp();
        }
        t += rng.exp(1.0 / mean_low);
    }
    if let Some((s, l)) = long_state {
        ivs.push((s, s + l));
    }
    let ramp = QRN_TG_RAMP_MS / 1000.0;
    let mut gate = vec![0.0f32; n];
    for (a, b) in ivs {
        let i0 = (((a - ramp) * FS).floor().max(0.0)) as usize;
        let i1 = (((b + ramp) * FS).ceil() as usize).min(n);
        for (i, g) in gate.iter_mut().enumerate().take(i1).skip(i0) {
            let t = i as f64 / FS;
            let v = up((t - a) / ramp + 1.0).min(1.0 - up((t - b) / ramp));
            *g = g.max(v as f32);
        }
    }
    gate
}

/// Adds the interferer to `buf`; `sigma` is the noise std-dev its level refers to.
fn add_source(buf: &mut [f32], src: &QrnSource, snr_db: f64, sigma: f64, rng: &mut Rng) {
    const FS: f64 = 8000.0;
    let amp_of = |level_db: f64| PRIMARY_AMPLITUDE * 10f64.powf((level_db - snr_db) / 20.0);
    let phase = rng.range(0.0, 2.0 * PI);
    let n = buf.len();
    match src.interf {
        QrnInterf::Telegraph { duty, level_db } => {
            let gate = telegraph_gate(n, duty, src.long_state, rng);
            let a = amp_of(level_db);
            for (i, (x, g)) in buf.iter_mut().zip(&gate).enumerate() {
                let w = 2.0 * PI * src.freq_hz * i as f64 / FS + phase;
                *x += (a * f64::from(*g) * w.cos()) as f32;
            }
        }
        QrnInterf::Flutter { depth, level_db } => {
            let a = amp_of(level_db) / (1.0 + depth);
            let ph2 = rng.range(0.0, 2.0 * PI);
            for (i, x) in buf.iter_mut().enumerate() {
                let t = i as f64 / FS;
                let m = 1.0 + depth * (2.0 * PI * src.flutter_hz * t + ph2).sin();
                let w = 2.0 * PI * src.freq_hz * t + phase;
                *x += (a * m * w.cos()) as f32;
            }
        }
        QrnInterf::Sweep { level_db } => {
            let a = amp_of(level_db);
            let rate = src.sweep_dir * QRN_SWEEP_SPAN_HZ / QRN_SWEEP_PERIOD_S;
            // frequency f0 + rate * (t mod period); phase = integral over the sawtooth
            for (i, x) in buf.iter_mut().enumerate() {
                let t = i as f64 / FS;
                let k = (t / QRN_SWEEP_PERIOD_S).floor();
                let tau = t - k * QRN_SWEEP_PERIOD_S;
                let per = QRN_SWEEP_PERIOD_S;
                let full = src.freq_hz * per + 0.5 * rate * per * per;
                let cyc = src.freq_hz * tau + 0.5 * rate * tau * tau;
                let w = 2.0 * PI * (k * full + cyc) + phase;
                *x += (a * w.cos()) as f32;
            }
        }
        QrnInterf::Impulses { rate_hz, level_db } => {
            let q = Qrn::Impulses {
                rate_hz,
                level_db,
                level_sigma_db: 2.0,
            };
            add_qrn(buf, &q, sigma, rng);
        }
        QrnInterf::Crashes { rate_hz, level_db } => {
            let q = Qrn::Crashes {
                rate_hz,
                dur_ms_min: 20.0,
                dur_ms_max: 50.0,
                level_db,
            };
            add_qrn(buf, &q, sigma, rng);
        }
    }
}

/// Renders a scene: the CW station and the noise, then the interferers, then the receiver
/// (the filter of the impulse cells, the level of -20 dBFS RMS).
pub fn render_scene(scene: &QrnScene) -> (Vec<f32>, Labels) {
    let (mut buf, labels) = render(&scene.scenario);
    let snr = scene.scenario.snr_db;
    let sigma = awgn_sigma(PRIMARY_AMPLITUDE, snr);
    let root = Rng::from_seed(scene.scenario.seed).fork(7);
    for (i, src) in scene.sources.iter().enumerate() {
        add_source(&mut buf, src, snr, sigma, &mut root.fork(i as u64));
    }
    apply_rx(&mut buf, &scene.rx);
    (buf, labels)
}

/// Renders a clip (a convenience for the benchmark and the tests).
pub fn qrn_clip(cell: &QrnCell, clip: u32) -> (QrnScene, Vec<f32>, Labels) {
    let scene = qrn_scene(cell, clip);
    let (audio, labels) = render_scene(&scene);
    (scene, audio, labels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn find(n: &str) -> QrnCell {
        qrn_cells().into_iter().find(|c| c.name == n).unwrap()
    }

    fn power(x: &[f32]) -> f64 {
        x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / x.len().max(1) as f64
    }

    #[test]
    fn cells_are_unique_and_complete() {
        let cells = qrn_cells();
        assert_eq!(cells.len(), 50);
        let ids: HashSet<u64> = cells.iter().map(|c| c.id).collect();
        let names: HashSet<&str> = cells.iter().map(|c| c.name.as_str()).collect();
        assert_eq!((ids.len(), names.len()), (50, 50));
        let count = |g: QrnGroup| cells.iter().filter(|c| c.group == g).count();
        assert_eq!(
            (
                count(QrnGroup::Interf),
                count(QrnGroup::Near),
                count(QrnGroup::Control),
                count(QrnGroup::Cw)
            ),
            (20, 6, 2, 22)
        );
        for n in [
            "tg-d5-l+10",
            "tg-d15-l+30",
            "flutter-m100-l+20",
            "sweep-l+30",
            "impulses-r10-l+35",
            "crashes-r1-l+10",
            "near-d300-cw+15",
            "control-cw+5",
            "cw-machine-s-6",
            "cw-paddle-s-14",
            "cw-paddle-s+3",
            "cw-ray1.0-s+10",
            "cw-rice3-s+0",
            "cw-sine25-s+0",
            "cw-jitter-22wpm-s+5",
            "cw-slow-10wpm-s+5",
            "cw-fast-45wpm-s+10",
            "cw-drift-s+5",
        ] {
            assert!(names.contains(n), "{n}");
        }
        assert_eq!(cells[0].id, 1);
        assert_eq!(find("near-d100-cw+5").delta_hz, 100.0);
    }

    #[test]
    fn scenes_follow_the_definition() {
        for c in qrn_cells() {
            for clip in 0..3 {
                let sc = qrn_scene(&c, clip);
                assert!(sc.scenario.validate().is_ok(), "{}", c.name);
                assert_eq!(sc.sources.len(), usize::from(c.interf.is_some()));
                assert_eq!(sc.callsign.is_some(), c.cw.is_some(), "{}", c.name);
                if let Some(cw) = &c.cw {
                    let p = &sc.scenario.primary;
                    assert_eq!(sc.scenario.snr_db, cw.snr_db);
                    assert!(p.text.starts_with("CQ TEST "), "{}", c.name);
                    assert!((QRN_FREQ_HZ.0..=QRN_FREQ_HZ.1).contains(&p.tx.freq_hz));
                    if cw.wpm > 0.0 {
                        assert_eq!(p.fist.wpm, cw.wpm);
                    } else {
                        assert!((QRN_CW_WPM.0..=QRN_CW_WPM.1).contains(&p.fist.wpm));
                    }
                    assert_eq!(p.tx.chirp_hz != 0.0, cw.drift);
                    if cw.key == QrnKey::Jitter {
                        assert!(p.fist.jitter_mark >= QRN_JITTER.0);
                        assert!(p.fist.jitter_gap >= QRN_JITTER.0);
                    }
                } else {
                    assert!(sc.scenario.primary.text.is_empty());
                    assert_eq!(sc.scenario.min_content_s, QRN_CONTENT_S);
                }
                if let (Some(src), Some(_)) = (sc.sources.first(), &c.cw) {
                    let d = (src.freq_hz - sc.scenario.primary.tx.freq_hz).abs();
                    assert!((d - c.delta_hz).abs() < 1e-9, "{}", c.name);
                    assert!(
                        (QRN_NEAR_RANGE_HZ.0..=QRN_NEAR_RANGE_HZ.1).contains(&src.freq_hz),
                        "{}",
                        c.name
                    );
                }
                let filtered = matches!(
                    c.interf,
                    Some(QrnInterf::Impulses { .. } | QrnInterf::Crashes { .. })
                );
                assert_eq!(sc.rx.filter.is_some(), filtered, "{}", c.name);
                assert_eq!(sc.rx.out_rms_dbfs, Some(-20.0));
            }
        }
    }

    #[test]
    fn telegraph_statistics_match_the_design() {
        let mut rng = Rng::from_seed(11);
        let n = 8000 * 600;
        let g = telegraph_gate(n, 0.10, None, &mut rng);
        let open = g.iter().filter(|&&v| v > 0.5).count() as f64 / n as f64;
        assert!((open - 0.10).abs() < 0.02, "duty {open}");
        // crossings per second: about 5.8 for these numbers (episodes of three pulses)
        let cross = g
            .windows(2)
            .filter(|w| (w[0] > 0.5) != (w[1] > 0.5))
            .count() as f64
            / 600.0;
        assert!((3.0..8.0).contains(&cross), "crossings {cross}");
        // a long state keeps the gate open for its whole length
        let l = telegraph_gate(8000 * 20, 0.05, Some((5.0, 3.0)), &mut Rng::from_seed(2));
        assert!(l[(5.1 * 8000.0) as usize..(7.9 * 8000.0) as usize]
            .iter()
            .all(|&v| v > 0.99));
    }

    #[test]
    fn levels_follow_the_snr_definition() {
        // a telegraph with duty 1 would be a carrier; the flutter carrier at depth 0 is one
        let c = QrnCell {
            id: 900,
            name: "t".into(),
            group: QrnGroup::Interf,
            interf: Some(QrnInterf::Flutter {
                depth: 0.0,
                level_db: 20.0,
            }),
            delta_hz: 0.0,
            cw: None,
        };
        let sc = qrn_scene(&c, 0);
        let mut noise_only = sc.clone();
        noise_only.sources.clear();
        noise_only.rx = RxParams::default();
        let mut with = sc;
        with.rx = RxParams::default();
        let (a, _) = render_scene(&noise_only);
        let (b, _) = render_scene(&with);
        // noise power in the 2500 Hz band scaled to the whole band, versus the carrier's power
        let noise_p = power(&a);
        let carrier_p = power(&b) - noise_p;
        let snr = carrier_p / (noise_p * 2500.0 / 4000.0);
        let db = 10.0 * snr.log10();
        assert!((db - 20.0).abs() < 0.7, "{db} dB");
    }

    #[test]
    fn sweep_covers_its_span_and_range_is_reported() {
        let c = find("sweep-l+20");
        let (sc, audio, l) = qrn_clip(&c, 0);
        assert!(l.duration_s >= 44.0);
        let (lo, hi) = sc.sources[0].freq_range_hz();
        assert!((hi - lo - QRN_SWEEP_SPAN_HZ).abs() < 1e-9);
        // the zero crossing rate in the first second of a period is near the starting frequency
        let f0 = sc.sources[0].freq_hz;
        let seg = &audio[(QRN_SWEEP_PERIOD_S * 8000.0) as usize
            ..((QRN_SWEEP_PERIOD_S + 0.5) * 8000.0) as usize];
        let zc = seg
            .windows(2)
            .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
            .count() as f64;
        let f_est = zc / 2.0 / 0.5;
        assert!((f_est - f0).abs() < 25.0, "{f_est} vs {f0}");
    }

    #[test]
    fn clips_are_long_deterministic_and_seeds_differ() {
        for n in [
            "tg-d10-l+20",
            "near-d50-cw+5",
            "cw-sine25-s+0",
            "crashes-r1-l+10",
        ] {
            let c = find(n);
            let (_, a, l) = qrn_clip(&c, 1);
            assert!(l.duration_s >= 44.0, "{n}: {}", l.duration_s);
            let (_, b, _) = qrn_clip(&c, 1);
            assert!(a.iter().zip(&b).all(|(p, q)| p.to_bits() == q.to_bits()));
            assert_ne!(qrn_scene(&c, 1), qrn_scene(&c, 2));
            assert!(a.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
            // the level of every suite: -20 dBFS RMS
            let db = 10.0 * power(&a).log10();
            assert!((db + 20.0).abs() < 0.5, "{n}: {db}");
        }
    }

    #[test]
    fn seeds_do_not_collide() {
        let mut seen = HashSet::new();
        for c in qrn_cells() {
            for clip in 0..QRN_CLIPS {
                assert!(seen.insert(qrn_scene(&c, clip).scenario.seed), "{}", c.name);
            }
        }
    }
}
