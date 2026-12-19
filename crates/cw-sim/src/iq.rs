//! Synthetic wideband IQ scenes (M20): complex noise plus keyed stations at baseband offsets.
//!
//! The scene is what an SDR channel of `sample_rate` Hz around some centre frequency delivers:
//! station `k` is a keyed complex tone at `offset_hz` from the centre. SNR is the SPEC §5
//! definition extended to a complex signal: `A²` over `N0 · 2500` with `N0 = 2σ²/fs`.

use crate::keying::{key_text, Fist, Keying};
use crate::textgen::gen_callsign;
use cw_core::rng::Rng;
use cw_core::token::encode_lossy;
use std::f64::consts::PI;

/// Rise and fall time of the keying envelope, seconds (as `tx::TxParams::clean`).
const RAMP_S: f64 = 0.005;

/// One station of a scene.
#[derive(Clone, Debug, PartialEq)]
pub struct IqStation {
    /// Text sent (may be empty for a pure carrier).
    pub text: String,
    /// Speed, WPM (machine keying).
    pub wpm: f64,
    /// Frequency relative to the centre of the scene, Hz.
    pub offset_hz: f64,
    /// SNR in 2500 Hz, dB.
    pub snr_db: f64,
    /// Start of the first transmission, seconds from the start of the scene.
    pub start_s: f64,
    /// When set, the text is repeated with this pause until the end of the scene.
    pub repeat_gap_s: Option<f64>,
    /// A continuous carrier from `start_s` instead of keyed text.
    pub carrier: bool,
}

/// A scene: noise and stations.
#[derive(Clone, Debug, PartialEq)]
pub struct IqScene {
    /// Seed of all random draws.
    pub seed: u64,
    /// Frames per second.
    pub sample_rate: u32,
    /// Length, seconds.
    pub duration_s: f64,
    /// Noise power `E[I² + Q²]` in dB relative to full scale 1.0.
    pub noise_dbfs: f64,
    /// The stations.
    pub stations: Vec<IqStation>,
}

fn up(u: f64) -> f64 {
    if u <= 0.0 {
        0.0
    } else if u >= 1.0 {
        1.0
    } else {
        0.5 - 0.5 * (PI * u).cos()
    }
}

fn ramp(dt: f64) -> f64 {
    up(dt / RAMP_S)
}

/// Keying of a station's text (deterministic: machine keying has no random draws).
fn station_keying(st: &IqStation, rng: &mut Rng) -> Keying {
    key_text(&encode_lossy(&st.text), &Fist::machine(st.wpm), rng)
}

/// Duration of one transmission of `text` at `wpm`, seconds.
pub fn tx_duration_s(text: &str, wpm: f64) -> f64 {
    let mut r = Rng::from_seed(0);
    key_text(&encode_lossy(text), &Fist::machine(wpm), &mut r).duration_s
}

/// Start times of every transmission of a station inside a scene of `duration_s` seconds.
pub fn station_starts(st: &IqStation, duration_s: f64) -> Vec<f64> {
    let mut v = Vec::new();
    match st.repeat_gap_s {
        Some(gap) if !st.carrier => {
            let period = tx_duration_s(&st.text, st.wpm) + gap.max(0.0);
            if period <= 0.0 {
                return v;
            }
            let mut t = st.start_s;
            while t < duration_s {
                v.push(t);
                t += period;
            }
        }
        _ => {
            if st.start_s < duration_s {
                v.push(st.start_s);
            }
        }
    }
    v
}

/// Renders the scene to `(I, Q)` frames. Deterministic: the same scene gives the same bits.
pub fn render_iq(scene: &IqScene) -> Vec<(f32, f32)> {
    let fs = f64::from(scene.sample_rate);
    let n = (scene.duration_s * fs).round().max(0.0) as usize;
    let sigma = (10f64.powf(scene.noise_dbfs / 10.0) / 2.0).sqrt();
    let root = Rng::from_seed(scene.seed);
    let mut nr = root.fork(3);
    let mut out: Vec<(f32, f32)> = Vec::with_capacity(n);
    for _ in 0..n {
        let re = sigma * nr.normal();
        let im = sigma * nr.normal();
        out.push((re as f32, im as f32));
    }
    let n0 = 2.0 * sigma * sigma / fs;
    let mut env = vec![0.0f32; n];
    for (k, st) in scene.stations.iter().enumerate() {
        let r = root.fork(100 + k as u64);
        let amp = (10f64.powf(st.snr_db / 10.0) * n0 * 2500.0).sqrt();
        let phase0 = 2.0 * PI * r.fork(2).f64();
        // Envelope of this station.
        env.iter_mut().for_each(|e| *e = 0.0);
        if st.carrier {
            let s0 = st.start_s;
            let lo = (s0 * fs).floor().max(0.0) as usize;
            for (i, e) in env.iter_mut().enumerate().skip(lo) {
                *e = ramp(i as f64 / fs - s0) as f32;
            }
        } else {
            let keying = station_keying(st, &mut r.fork(1));
            for start in station_starts(st, scene.duration_s) {
                for m in &keying.marks {
                    let lo = ((start + m.t_on) * fs).floor().max(0.0);
                    let hi = ((start + m.t_off + RAMP_S) * fs).ceil() + 1.0;
                    if hi < 0.0 || lo >= n as f64 {
                        continue;
                    }
                    let (lo, hi) = (lo as usize, (hi as usize).min(n));
                    for (i, e) in env.iter_mut().enumerate().take(hi).skip(lo) {
                        let t = i as f64 / fs - start;
                        let v = ramp(t - m.t_on) * (1.0 - ramp(t - m.t_off));
                        if v as f32 > *e {
                            *e = v as f32;
                        }
                    }
                }
            }
        }
        // Rotating phasor, renormalised often; exact at the start of every block.
        let w = 2.0 * PI * st.offset_hz / fs;
        let (ws, wc) = w.sin_cos();
        let mut i0 = 0usize;
        while i0 < n {
            let i1 = (i0 + 4096).min(n);
            let (s, c) = (phase0 + w * i0 as f64).sin_cos();
            let (mut zr, mut zi) = (c, s);
            for i in i0..i1 {
                let e = f64::from(env[i]);
                if e > 0.0 {
                    out[i].0 += (amp * e * zr) as f32;
                    out[i].1 += (amp * e * zi) as f32;
                }
                let nr_ = zr * wc - zi * ws;
                zi = zr * ws + zi * wc;
                zr = nr_;
            }
            i0 = i1;
        }
    }
    out
}

/// A hole of exact zeros cut into a rendered scene, like the one `pcmrecord` leaves when it loses
/// packets (T20.18). Applied after rendering, so the rest of the scene is bit-identical.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hole {
    /// Start, seconds from the start of the scene.
    pub at_s: f64,
    /// Length, milliseconds.
    pub len_ms: f64,
}

/// The frames `[start, start + len)` of `hole` in a scene of `total` frames at `sample_rate`:
/// `start = round(at_s * fs)`, `len = round(len_ms / 1000 * fs)`, both cut to the scene.
/// A hole entirely outside the scene has length 0.
pub fn hole_frames(hole: &Hole, sample_rate: u32, total: usize) -> (usize, usize) {
    let fs = f64::from(sample_rate);
    let start = ((hole.at_s * fs).round().max(0.0) as usize).min(total);
    let len = ((hole.len_ms / 1000.0 * fs).round().max(0.0) as usize).min(total - start);
    (start, len)
}

/// Sets the frames of every hole to exact zeros (I = Q = 0.0) and returns the `(start, len)` of
/// each hole in frames, in the order given. With no holes `frames` is not touched.
pub fn apply_holes(
    frames: &mut [(f32, f32)],
    sample_rate: u32,
    holes: &[Hole],
) -> Vec<(usize, usize)> {
    let mut out = Vec::with_capacity(holes.len());
    for h in holes {
        let (start, len) = hole_frames(h, sample_rate, frames.len());
        for f in &mut frames[start..start + len] {
            *f = (0.0, 0.0);
        }
        out.push((start, len));
    }
    out
}

/// Preset scenes of the data command `iq gen`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IqPreset {
    /// Five stations "CQ TEST <call> <call> TEST", SNR +10, +6, +3, 0, -3 dB.
    Demo,
    /// Many stations with random offsets (at least `min_spacing_hz` apart) and SNR.
    Crowd,
    /// Noise only.
    Noise,
}

/// Parameters of [`preset_scene`].
#[derive(Clone, Debug, PartialEq)]
pub struct PresetParams {
    /// Which preset.
    pub preset: IqPreset,
    /// Number of stations for `Crowd`.
    pub stations: usize,
    /// Minimum distance between stations for `Crowd`, Hz.
    pub min_spacing_hz: f64,
    /// Frames per second.
    pub sample_rate: u32,
    /// Length, seconds.
    pub duration_s: f64,
    /// Noise power, dBFS.
    pub noise_dbfs: f64,
    /// Seed.
    pub seed: u64,
}

/// Builds a preset scene (stations carry text `CQ TEST <call> <call> [TEST]`; the callsign is
/// the third word).
pub fn preset_scene(p: &PresetParams) -> IqScene {
    let mut r = Rng::from_seed(p.seed).fork(7);
    let fs = f64::from(p.sample_rate);
    let half = 0.45 * fs;
    let mut stations = Vec::new();
    match p.preset {
        IqPreset::Noise => {}
        IqPreset::Demo => {
            let snrs = [10.0, 6.0, 3.0, 0.0, -3.0];
            let slots = [-0.85, -0.4, 0.05, 0.45, 0.85];
            for (k, (&snr, &slot)) in snrs.iter().zip(slots.iter()).enumerate() {
                let call = gen_callsign(&mut r);
                stations.push(IqStation {
                    text: format!("CQ TEST {call} {call} TEST"),
                    wpm: r.range(24.0, 34.0).round(),
                    offset_hz: (slot * half * 0.99 + r.range(-0.03, 0.03) * half).round(),
                    snr_db: snr,
                    start_s: 0.5 + 0.7 * k as f64,
                    repeat_gap_s: Some(4.0),
                    carrier: false,
                });
            }
        }
        IqPreset::Crowd => {
            let mut offsets: Vec<f64> = Vec::new();
            while offsets.len() < p.stations {
                let mut tries = 0;
                loop {
                    let o = r.range(-half, half).round();
                    tries += 1;
                    if offsets.iter().all(|x| (x - o).abs() >= p.min_spacing_hz) || tries > 10_000 {
                        if tries <= 10_000 {
                            offsets.push(o);
                        }
                        break;
                    }
                }
                if tries > 10_000 {
                    break;
                }
            }
            for o in offsets {
                let call = gen_callsign(&mut r);
                stations.push(IqStation {
                    text: format!("CQ TEST {call} {call}"),
                    wpm: r.range(20.0, 36.0).round(),
                    offset_hz: o,
                    snr_db: r.range(-3.0, 20.0),
                    start_s: r.range(0.0, 8.0),
                    repeat_gap_s: Some(4.0),
                    carrier: false,
                });
            }
        }
    }
    IqScene {
        seed: p.seed,
        sample_rate: p.sample_rate,
        duration_s: p.duration_s,
        noise_dbfs: p.noise_dbfs,
        stations,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> IqScene {
        IqScene {
            seed: 5,
            sample_rate: 20_000,
            duration_s: 2.0,
            noise_dbfs: -40.0,
            stations: vec![IqStation {
                text: "CQ".into(),
                wpm: 25.0,
                offset_hz: 1500.0,
                snr_db: 10.0,
                start_s: 0.2,
                repeat_gap_s: Some(0.5),
                carrier: false,
            }],
        }
    }

    #[test]
    fn deterministic() {
        let a = render_iq(&scene());
        let b = render_iq(&scene());
        assert_eq!(a.len(), 40_000);
        assert!(a
            .iter()
            .zip(&b)
            .all(|(x, y)| x.0.to_bits() == y.0.to_bits() && x.1.to_bits() == y.1.to_bits()));
        let mut s = scene();
        s.seed = 6;
        assert_ne!(render_iq(&s), a);
    }

    #[test]
    fn noise_power_matches() {
        let mut s = scene();
        s.stations.clear();
        let x = render_iq(&s);
        let p: f64 = x
            .iter()
            .map(|&(i, q)| f64::from(i).powi(2) + f64::from(q).powi(2))
            .sum::<f64>()
            / x.len() as f64;
        assert!(
            (10.0 * p.log10() + 40.0).abs() < 0.15,
            "{}",
            10.0 * p.log10()
        );
    }

    #[test]
    fn starts_repeat_until_the_end() {
        let st = &scene().stations[0];
        let v = station_starts(st, 2.0);
        assert!(v.len() >= 2 && (v[0] - 0.2).abs() < 1e-12);
        let period = tx_duration_s("CQ", 25.0) + 0.5;
        assert!((v[1] - v[0] - period).abs() < 1e-9);
    }

    #[test]
    fn presets_have_the_documented_shape() {
        let mk = |preset| PresetParams {
            preset,
            stations: 30,
            min_spacing_hz: 400.0,
            sample_rate: 100_000,
            duration_s: 10.0,
            noise_dbfs: -50.0,
            seed: 1,
        };
        let demo = preset_scene(&mk(IqPreset::Demo));
        assert_eq!(demo.stations.len(), 5);
        assert!(demo.stations.iter().all(|s| s.offset_hz.abs() <= 45_000.0));
        let crowd = preset_scene(&mk(IqPreset::Crowd));
        assert_eq!(crowd.stations.len(), 30);
        let mut o: Vec<f64> = crowd.stations.iter().map(|s| s.offset_hz).collect();
        o.sort_by(f64::total_cmp);
        assert!(o.windows(2).all(|w| w[1] - w[0] >= 400.0));
        assert!(preset_scene(&mk(IqPreset::Noise)).stations.is_empty());
    }

    #[test]
    fn holes_zero_exactly_their_frames_and_nothing_else() {
        let x = render_iq(&scene());
        let mut y = x.clone();
        assert!(apply_holes(&mut y, 20_000, &[]).is_empty());
        assert_eq!(x, y);
        let holes = [
            Hole {
                at_s: 0.5,
                len_ms: 100.0,
            },
            Hole {
                at_s: 1.9,
                len_ms: 500.0,
            }, // runs over the end: cut
        ];
        let r = apply_holes(&mut y, 20_000, &holes);
        assert_eq!(r, vec![(10_000, 2000), (38_000, 2000)]);
        for (i, (a, b)) in x.iter().zip(&y).enumerate() {
            let inside = (10_000..12_000).contains(&i) || i >= 38_000;
            if inside {
                assert_eq!(*b, (0.0, 0.0));
            } else {
                assert_eq!(a, b);
            }
        }
        assert_eq!(
            hole_frames(
                &Hole {
                    at_s: 9.0,
                    len_ms: 5.0
                },
                20_000,
                100
            ),
            (100, 0)
        );
    }
}
