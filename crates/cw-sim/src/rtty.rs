//! RTTY (AFSK) signal generator with labels (M36, T36.2, SPEC §17.7).
//!
//! A separate module: it calls the shared noise, QRN and fading functions but changes nothing in the
//! CW generator, so the frozen CW sets cannot change.

use crate::error::SimError;
use crate::fading::{fading_gain, Fading};
use crate::noise::{add_awgn, add_qrn, awgn_sigma, Qrn};
use cw_core::ita2::{self, code_bits};
use cw_core::rng::Rng;
use cw_core::token;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// Sample rate of the generated audio (SPEC §1).
pub const FS: f64 = 8000.0;
/// Default baud rate (SPEC §17.1).
pub const RTTY_BAUD: f64 = 45.45;
/// Default shift (SPEC §17.1).
pub const RTTY_SHIFT_HZ: f64 = 170.0;
/// Default centre of the tone pair (SPEC §17.1).
pub const RTTY_CENTER_HZ: f64 = 2210.0;
/// Bits per character: start, five data bits, 1.5 stop bits (SPEC §17.1).
pub const RTTY_CHAR_BITS: f64 = 7.5;
/// Longest scenario the generator accepts, seconds.
pub const MAX_DURATION_S: f64 = 600.0;

/// What the transmitter sends while it has no text.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Idle {
    /// A steady mark tone.
    Mark,
    /// Repeated LTRS characters ("diddle").
    Diddle,
}

/// Transmitter parameters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RttyTx {
    /// Centre of the tone pair at the start, Hz.
    pub center_hz: f64,
    /// Mark–space distance, Hz.
    pub shift_hz: f64,
    /// Nominal baud rate.
    pub baud: f64,
    /// Swap the tones (SPEC §17.5).
    pub reverse: bool,
    /// Assume an unshift-on-space receiver when encoding.
    pub usos: bool,
    /// Carrier amplitude.
    pub amplitude: f64,
    /// Linear frequency drift, Hz per minute.
    pub drift_hz_per_min: f64,
    /// Baud rate error in parts per million.
    pub baud_error_ppm: f64,
    /// Length of the moving average that smooths the frequency at bit edges, ms (0 = hard switch).
    pub smooth_ms: f64,
    /// Idle signal before and after the text.
    pub idle: Idle,
    /// Idle time before the text, seconds.
    pub lead_s: f64,
    /// Idle time after the text, seconds.
    pub tail_s: f64,
    /// Send CR LF after the leading LTRS and at the end of the text, as RTTY macros do (T36.20).
    /// Not part of the reference tokens. Off in the draft sets.
    #[serde(default)]
    pub crlf: bool,
}

impl Default for RttyTx {
    fn default() -> Self {
        RttyTx {
            center_hz: RTTY_CENTER_HZ,
            shift_hz: RTTY_SHIFT_HZ,
            baud: RTTY_BAUD,
            reverse: false,
            usos: true,
            amplitude: 0.1,
            drift_hz_per_min: 0.0,
            baud_error_ppm: 0.0,
            smooth_ms: 0.0,
            idle: Idle::Mark,
            lead_s: 0.5,
            tail_s: 0.5,
            crlf: false,
        }
    }
}

/// Propagation model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RttyFading {
    /// No fading.
    None,
    /// One path with a gain from [`Fading`] (the same for both tones).
    Flat {
        /// The gain model.
        fading: Fading,
    },
    /// Two independent Rayleigh paths of equal mean power, the second delayed (Watterson model): fading is
    /// selective, mark and space fade at different times.
    TwoPath {
        /// Maximum Doppler shift of each path's Rayleigh process, Hz.
        doppler_hz: f64,
        /// Delay of the second path, ms.
        delay_ms: f64,
    },
}

/// Another RTTY station next to the wanted one (random text, its own timing).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RttyInterferer {
    /// Centre offset from the wanted signal, Hz.
    pub offset_hz: f64,
    /// Level relative to the wanted signal, dB.
    pub level_db: f64,
}

/// One RTTY clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RttyScenario {
    /// Seed of all random draws.
    pub seed: u64,
    /// Text in the SPEC §2 form; tokens without an RTTY code are dropped (D3).
    pub text: String,
    /// Transmitter.
    pub tx: RttyTx,
    /// SNR per SPEC §5 / §17.6; `None` = no noise.
    pub snr_db: Option<f64>,
    /// Propagation.
    pub fading: RttyFading,
    /// Atmospheric noise, levels relative to the AWGN sigma (needs `snr_db`).
    pub qrn: Option<Qrn>,
    /// Neighbouring stations.
    pub interferers: Vec<RttyInterferer>,
}

impl RttyScenario {
    /// A clean scenario with default transmitter, no noise and no fading.
    pub fn clean(text: &str, seed: u64) -> Self {
        RttyScenario {
            seed,
            text: text.to_string(),
            tx: RttyTx::default(),
            snr_db: None,
            fading: RttyFading::None,
            qrn: None,
            interferers: Vec::new(),
        }
    }
}

/// One transmitted 5-bit character.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RttyCharLabel {
    /// Stream time of the start bit's leading edge, seconds.
    pub t_start: f64,
    /// Stream time of the end of the stop bit, seconds.
    pub t_end: f64,
    /// The code.
    pub code: u8,
    /// True for idle (diddle) characters before and after the text.
    pub idle: bool,
}

/// Labels of a clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RttyLabels {
    /// Reference tokens: the text's tokens that have an RTTY code (scoring reference, SPEC §11).
    pub tokens: Vec<u8>,
    /// Every transmitted character in order.
    pub chars: Vec<RttyCharLabel>,
    /// Stream time of the first text character, seconds.
    pub t_text_start: f64,
    /// Stream time of the end of the last text character, seconds.
    pub t_text_end: f64,
    /// Clip length, seconds.
    pub duration_s: f64,
}

/// Keying of one transmitter: the times at which the tone changes.
struct Keying {
    /// `(t_end, mark)` runs, in order.
    runs: Vec<(f64, bool)>,
    labels: Vec<RttyCharLabel>,
    t_text_start: f64,
    t_text_end: f64,
    duration: f64,
}

fn keying(codes: &[u8], tx: &RttyTx) -> Result<Keying, SimError> {
    let baud = tx.baud * (1.0 + tx.baud_error_ppm * 1e-6);
    if !(baud.is_finite() && baud > 1.0 && baud < 1000.0) {
        return Err(SimError::Invalid(format!("baud {baud}")));
    }
    let tb = 1.0 / baud;
    let tc = RTTY_CHAR_BITS * tb;
    let mut runs: Vec<(f64, bool)> = Vec::new();
    let mut labels = Vec::new();
    let mut t = 0.0;
    let push_char = |t: &mut f64,
                     code: u8,
                     idle: bool,
                     runs: &mut Vec<(f64, bool)>,
                     labels: &mut Vec<RttyCharLabel>| {
        let t0 = *t;
        runs.push((t0 + tb, false));
        for (i, b) in code_bits(code).into_iter().enumerate() {
            runs.push((t0 + (2 + i) as f64 * tb, b));
        }
        runs.push((t0 + tc, true));
        *t = t0 + tc;
        labels.push(RttyCharLabel {
            t_start: t0,
            t_end: *t,
            code,
            idle,
        });
    };
    let idle =
        |t: &mut f64, secs: f64, runs: &mut Vec<(f64, bool)>, labels: &mut Vec<RttyCharLabel>| {
            match tx.idle {
                Idle::Mark => {
                    *t += secs.max(0.0);
                    runs.push((*t, true));
                }
                Idle::Diddle => {
                    let n = (secs.max(0.0) / tc).floor() as usize;
                    for _ in 0..n {
                        push_char(t, ita2::LTRS, true, runs, labels);
                    }
                }
            }
        };
    idle(&mut t, tx.lead_s, &mut runs, &mut labels);
    let t_text_start = t;
    for &c in codes {
        push_char(&mut t, c, false, &mut runs, &mut labels);
    }
    let t_text_end = t;
    idle(&mut t, tx.tail_s, &mut runs, &mut labels);
    if t > MAX_DURATION_S {
        return Err(SimError::Invalid(format!("clip of {t:.1} s is too long")));
    }
    Ok(Keying {
        runs,
        labels,
        t_text_start,
        t_text_end,
        duration: t,
    })
}

/// Instantaneous frequency per sample (n samples).
fn frequencies(k: &Keying, tx: &RttyTx, n: usize) -> Vec<f64> {
    let half = tx.shift_hz / 2.0;
    let (mark_off, space_off) = if tx.reverse {
        (half, -half)
    } else {
        (-half, half)
    };
    let mut out = Vec::with_capacity(n);
    let mut r = 0;
    for i in 0..n {
        let t = i as f64 / FS;
        while r + 1 < k.runs.len() && t >= k.runs[r].0 {
            r += 1;
        }
        let mark = k.runs.get(r).is_none_or(|run| run.1);
        let centre = tx.center_hz + tx.drift_hz_per_min * t / 60.0;
        out.push(centre + if mark { mark_off } else { space_off });
    }
    let w = (tx.smooth_ms * 1e-3 * FS).round() as usize;
    if w > 1 && n > 0 {
        let mut acc = 0.0;
        let mut sm = Vec::with_capacity(n);
        let lead = w / 2;
        // centred moving average; edges use the available samples
        let mut lo = 0usize;
        let mut hi = 0usize;
        for i in 0..n {
            let want_hi = (i + lead + 1).min(n);
            while hi < want_hi {
                acc += out[hi];
                hi += 1;
            }
            let want_lo = (i + lead + 1).saturating_sub(w);
            while lo < want_lo {
                acc -= out[lo];
                lo += 1;
            }
            sm.push(acc / (hi - lo) as f64);
        }
        return sm;
    }
    out
}

/// Phase per sample (continuous, wrapped to [0, 2π)), starting at `phi0`.
fn phases(freqs: &[f64], phi0: f64) -> Vec<f64> {
    let mut phi = phi0;
    freqs
        .iter()
        .map(|&f| {
            let p = phi;
            phi = (phi + 2.0 * PI * f / FS).rem_euclid(2.0 * PI);
            p
        })
        .collect()
}

/// The transmitted complex signal `a · exp(jφ)` after propagation (real part = audio).
fn propagate(
    phase: &[f64],
    amplitude: f64,
    fading: &RttyFading,
    rng: &mut Rng,
) -> Result<Vec<f32>, SimError> {
    let n = phase.len();
    let z = |i: usize| -> (f64, f64) {
        let (s, c) = phase[i].sin_cos();
        (amplitude * c, amplitude * s)
    };
    let out = match fading {
        RttyFading::None => (0..n).map(|i| z(i).0 as f32).collect(),
        RttyFading::Flat { fading } => {
            let g = fading_gain(fading, n, rng);
            (0..n)
                .map(|i| {
                    let (zr, zi) = z(i);
                    match &g {
                        Some(g) => (zr * f64::from(g[i].0) - zi * f64::from(g[i].1)) as f32,
                        None => zr as f32,
                    }
                })
                .collect()
        }
        RttyFading::TwoPath {
            doppler_hz,
            delay_ms,
        } => {
            if !(delay_ms.is_finite() && *delay_ms >= 0.0 && *delay_ms <= 20.0) {
                return Err(SimError::Invalid(format!("delay {delay_ms} ms")));
            }
            let d = (delay_ms * 1e-3 * FS).round() as usize;
            let ray = Fading::Rayleigh {
                doppler_hz: *doppler_hz,
            };
            let mut r1 = rng.fork(1);
            let mut r2 = rng.fork(2);
            let g1 = fading_gain(&ray, n, &mut r1).unwrap_or_default();
            let g2 = fading_gain(&ray, n, &mut r2).unwrap_or_default();
            let s = std::f64::consts::FRAC_1_SQRT_2;
            (0..n)
                .map(|i| {
                    let (ar, ai) = z(i);
                    let (gr, gi) = g1
                        .get(i)
                        .map_or((0.0, 0.0), |g| (f64::from(g.0), f64::from(g.1)));
                    let mut y = ar * gr - ai * gi;
                    if i >= d {
                        let (br, bi) = z(i - d);
                        let (hr, hi) = g2
                            .get(i)
                            .map_or((0.0, 0.0), |g| (f64::from(g.0), f64::from(g.1)));
                        y += br * hr - bi * hi;
                    }
                    (s * y) as f32
                })
                .collect()
        }
    };
    Ok(out)
}

/// Random text for an interferer: groups of letters and digits.
fn filler_text(rng: &mut Rng, seconds: f64) -> String {
    const ALNUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let n_chars = (seconds * 6.0) as usize + 8;
    let mut s = String::new();
    while s.len() < n_chars {
        let len = rng.int_range(2, 7);
        for _ in 0..len {
            s.push(char::from(*rng.pick(ALNUM)));
        }
        s.push(' ');
    }
    s
}

fn render_tx(
    codes: &[u8],
    tx: &RttyTx,
    n: Option<usize>,
    fading: &RttyFading,
    rng: &mut Rng,
) -> Result<(Vec<f32>, Keying), SimError> {
    if !(tx.shift_hz.is_finite() && tx.shift_hz > 0.0 && tx.center_hz.is_finite()) {
        return Err(SimError::Invalid("shift or centre".into()));
    }
    let k = keying(codes, tx)?;
    let n = n.unwrap_or((k.duration * FS).ceil() as usize);
    let freqs = frequencies(&k, tx, n);
    let phi0 = rng.fork(100).range(0.0, 2.0 * PI);
    let ph = phases(&freqs, phi0);
    let mut frng = rng.fork(2);
    let sig = propagate(&ph, tx.amplitude, fading, &mut frng)?;
    Ok((sig, k))
}

/// Renders a clip: audio at 8 kHz and labels. Deterministic for a given scenario.
pub fn render(sc: &RttyScenario) -> Result<(Vec<f32>, RttyLabels), SimError> {
    let tokens: Vec<u8> = token::encode_lossy(&sc.text)
        .into_iter()
        .filter(|&t| ita2::code_of(t).is_some())
        .collect();
    let mut codes =
        ita2::encode(&tokens, sc.tx.usos).map_err(|e| SimError::Invalid(format!("encode: {e}")))?;
    if sc.tx.crlf {
        // LTRS CR LF <text> CR LF (CR = 8, LF = 2, SPEC §17.2)
        codes.splice(1..1, [8u8, 2]);
        codes.extend([8u8, 2]);
    }
    let rng = Rng::from_seed(sc.seed);
    let (mut audio, k) = render_tx(&codes, &sc.tx, None, &sc.fading, &mut rng.fork(1))?;
    let n = audio.len();
    for (i, it) in sc.interferers.iter().enumerate() {
        let mut irng = rng.fork(10 + i as u64);
        let text = filler_text(&mut irng.fork(1), k.duration);
        let itok: Vec<u8> = token::encode_lossy(&text);
        let icodes = ita2::encode_lossy(&itok, true);
        let tx = RttyTx {
            center_hz: sc.tx.center_hz + it.offset_hz,
            amplitude: sc.tx.amplitude * 10f64.powf(it.level_db / 20.0),
            baud_error_ppm: irng.range(-200.0, 200.0),
            lead_s: irng.range(0.0, 0.3),
            tail_s: k.duration,
            ..sc.tx.clone()
        };
        let (sig, _) = render_tx(&icodes, &tx, Some(n), &sc.fading, &mut irng.fork(2))?;
        for (a, s) in audio.iter_mut().zip(sig) {
            *a += s;
        }
    }
    if let Some(snr) = sc.snr_db {
        let sigma = awgn_sigma(sc.tx.amplitude, snr);
        if let Some(q) = &sc.qrn {
            add_qrn(&mut audio, q, sigma, &mut rng.fork(3));
        }
        add_awgn(&mut audio, sigma, &mut rng.fork(4));
    } else if sc.qrn.is_some() {
        return Err(SimError::Invalid("qrn needs snr_db".into()));
    }
    let labels = RttyLabels {
        tokens,
        chars: k.labels,
        t_text_start: k.t_text_start,
        t_text_end: k.t_text_end,
        duration_s: n as f64 / FS,
    };
    Ok((audio, labels))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn power_at(x: &[f32], f: f64) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, &v) in x.iter().enumerate() {
            let (s, c) = (2.0 * PI * f * i as f64 / FS).sin_cos();
            re += f64::from(v) * c;
            im += f64::from(v) * s;
        }
        re * re + im * im
    }

    fn text() -> &'static str {
        "CQ TEST SP9ABC SP9ABC 599 15 TU RYRYRY THE QUICK BROWN FOX 0123456789"
    }

    #[test]
    fn deterministic_bit_for_bit() {
        let mut sc = RttyScenario::clean(text(), 7);
        sc.snr_db = Some(0.0);
        sc.fading = RttyFading::TwoPath {
            doppler_hz: 1.0,
            delay_ms: 2.0,
        };
        sc.interferers.push(RttyInterferer {
            offset_hz: 300.0,
            level_db: -6.0,
        });
        let (a, la) = render(&sc).unwrap();
        let (b, lb) = render(&sc).unwrap();
        assert_eq!(la, lb);
        assert!(a.iter().zip(&b).all(|(x, y)| x.to_bits() == y.to_bits()));
        sc.seed = 8;
        let (c, _) = render(&sc).unwrap();
        assert!(a.iter().zip(&c).any(|(x, y)| x.to_bits() != y.to_bits()));
    }

    #[test]
    fn spectrum_peaks_at_the_tones() {
        let sc = RttyScenario::clean(text(), 1);
        let (x, _) = render(&sc).unwrap();
        let x = &x[..x.len().min(32000)];
        let grid: Vec<f64> = (0..=400).map(|k| 2010.0 + k as f64).collect();
        let p: Vec<f64> = grid.iter().map(|&f| power_at(x, f)).collect();
        let best = |lo: f64, hi: f64| {
            grid.iter()
                .zip(&p)
                .filter(|(f, _)| **f >= lo && **f <= hi)
                .fold(
                    (0.0, -1.0),
                    |acc, (f, v)| if *v > acc.1 { (*f, *v) } else { acc },
                )
                .0
        };
        assert!((best(2010.0, 2210.0) - 2125.0).abs() <= 1.0);
        assert!((best(2210.0, 2410.0) - 2295.0).abs() <= 1.0);
    }

    #[test]
    fn snr_matches_spec() {
        let mut sc = RttyScenario::clean(text(), 3);
        let (clean, _) = render(&sc).unwrap();
        sc.snr_db = Some(-5.0);
        let (noisy, _) = render(&sc).unwrap();
        let n = clean.len() as f64;
        let ps: f64 = clean.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / n;
        let var: f64 = noisy
            .iter()
            .zip(&clean)
            .map(|(a, b)| f64::from(a - b).powi(2))
            .sum::<f64>()
            / n;
        let n0 = var / 4000.0;
        let snr = 10.0 * (ps / (n0 * 2500.0)).log10();
        assert!((snr + 5.0).abs() < 0.1, "{snr}");
    }

    #[test]
    fn character_timing_and_bits() {
        let sc = RttyScenario::clean("RYRY 599", 2);
        let (x, l) = render(&sc).unwrap();
        let text: Vec<&RttyCharLabel> = l.chars.iter().filter(|c| !c.idle).collect();
        let tc = 7.5 / RTTY_BAUD;
        for w in text.windows(2) {
            assert!((w[1].t_start - w[0].t_start - tc).abs() <= 1.0 / FS);
        }
        assert!((tc - 0.165).abs() < 1e-4);
        // the frequency in the middle of each bit is the expected tone
        let tb = 1.0 / RTTY_BAUD;
        for c in &text {
            let mut bits = vec![false];
            bits.extend(code_bits(c.code));
            bits.push(true);
            for (i, &b) in bits.iter().enumerate() {
                let t = c.t_start + (i as f64 + 0.5) * tb;
                let i0 = (t * FS) as usize - 40;
                let seg = &x[i0..i0 + 80];
                let (pm, ps) = (power_at(seg, 2125.0), power_at(seg, 2295.0));
                assert_eq!(pm > ps, b, "code {} bit {i}", c.code);
            }
        }
        let codes: Vec<u8> = text.iter().map(|c| c.code).collect();
        assert_eq!(
            ita2::decode_codes(&codes, true).unwrap().0,
            token::encode("RYRY 599").unwrap()
        );
        assert_eq!(l.tokens, token::encode("RYRY 599").unwrap());
    }

    #[test]
    fn reverse_swaps_tones_and_diddle_is_labelled() {
        let mut sc = RttyScenario::clean("E", 4);
        sc.tx.reverse = true;
        sc.tx.idle = Idle::Diddle;
        sc.tx.lead_s = 1.0;
        let (x, l) = render(&sc).unwrap();
        // idle LTRS = all mark bits; with reverse the mark tone is the upper one
        let seg = &x[2000..2080];
        assert!(power_at(seg, 2295.0) > power_at(seg, 2125.0));
        let idle = l.chars.iter().filter(|c| c.idle).count();
        assert_eq!(idle, 6 + 3); // floor(1.0 / 0.165) before, floor(0.5 / 0.165) after
        assert!(l
            .chars
            .iter()
            .filter(|c| c.idle)
            .all(|c| c.code == ita2::LTRS));
    }

    #[test]
    fn crlf_frames_the_text() {
        let mut sc = RttyScenario::clean("AB", 5);
        sc.tx.crlf = true;
        let (_, l) = render(&sc).unwrap();
        let codes: Vec<u8> = l.chars.iter().filter(|c| !c.idle).map(|c| c.code).collect();
        assert_eq!(codes, vec![31, 8, 2, 3, 25, 8, 2]);
        assert_eq!(token::decode(&l.tokens), "AB");
    }

    #[test]
    fn unencodable_tokens_are_dropped_from_reference() {
        let sc = RttyScenario::clean("A=B <SK>", 5);
        let (_, l) = render(&sc).unwrap();
        assert_eq!(token::decode(&l.tokens), "AB ");
    }

    #[test]
    fn invalid_parameters() {
        let mut sc = RttyScenario::clean("A", 6);
        sc.tx.baud = 0.0;
        assert!(render(&sc).is_err());
        let mut sc = RttyScenario::clean("A", 6);
        sc.qrn = Some(Qrn::Impulses {
            rate_hz: 1.0,
            level_db: 10.0,
            level_sigma_db: 1.0,
        });
        assert!(render(&sc).is_err());
        let mut sc = RttyScenario::clean("A", 6);
        sc.fading = RttyFading::TwoPath {
            doppler_hz: 1.0,
            delay_ms: 100.0,
        };
        assert!(render(&sc).is_err());
    }

    #[test]
    fn two_path_fading_is_selective() {
        // steady mark then steady space: with two paths delayed by 3 ms the tones fade differently
        let mut sc = RttyScenario::clean("", 9);
        sc.tx.lead_s = 20.0;
        sc.tx.tail_s = 0.0;
        sc.fading = RttyFading::TwoPath {
            doppler_hz: 0.5,
            delay_ms: 3.0,
        };
        let (mark, _) = render(&sc).unwrap();
        sc.tx.reverse = true; // the idle tone moves to the other frequency, same fading draws
        let (space, _) = render(&sc).unwrap();
        let env = |x: &[f32]| -> Vec<f64> {
            x.chunks(800)
                .map(|c| c.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>())
                .collect()
        };
        let (em, es) = (env(&mark), env(&space));
        let diff = em
            .iter()
            .zip(&es)
            .filter(|(a, b)| (10.0 * (**a / **b).log10()).abs() > 6.0)
            .count();
        assert!(diff > em.len() / 10, "{diff} of {}", em.len());
    }

    #[test]
    fn smoothing_keeps_tones() {
        let mut sc = RttyScenario::clean("RYRYRY", 10);
        sc.tx.smooth_ms = 4.0;
        let (x, l) = render(&sc).unwrap();
        let c = l.chars.iter().find(|c| !c.idle).unwrap();
        let t = c.t_start + 0.5 / RTTY_BAUD; // start bit = space
        let i0 = (t * FS) as usize - 40;
        assert!(power_at(&x[i0..i0 + 80], 2295.0) > power_at(&x[i0..i0 + 80], 2125.0));
    }
}
