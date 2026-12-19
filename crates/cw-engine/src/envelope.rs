//! Envelope features of a channel (T31.2): the shape of the on/off keying a channel's level
//! shows, computed from the 4 ms level stream of feature `idx 1` (a 32 ms window on the channel's
//! own bin against the noise reference, natural log of power: `4 * frame[1]`, SPEC section 8.4).
//!
//! Shared by the optional interference guard ([`crate::qrn_guard`]), which decides on them
//! causally, and by `cw-cli bench --suite qrn-v1`, which measures them (SPEC section 15.13).
//! Pure functions of the level stream: they change no decoding.

/// Seconds per feature frame.
pub const FRAME_S: f64 = 0.004;
/// The first seconds of a channel are skipped (cold noise reference).
pub const SKIP_S: f64 = 2.0;
/// Fewest seconds of envelope a feature needs.
pub const MIN_WINDOW_S: f64 = 6.0;
/// Percentile of the envelope taken as the low (noise) level.
const LO_PCT: f64 = 0.20;
/// Percentile of the envelope taken as the high level.
const HI_PCT: f64 = 0.98;
/// Envelopes whose contrast (natural log of power) is below this have no states.
const MIN_CONTRAST: f64 = 1.0;
/// Hysteresis of the threshold: on above `lo + 0.6 d`, off below `lo + 0.4 d`.
const HYST: (f64, f64) = (0.4, 0.6);
/// Shortest high state (frames) the dit/dah structure looks at, and fewest states for it.
const DD_MIN_FRAMES: usize = 3;
const DD_MIN_STATES: usize = 8;

/// Envelope features of a channel (natural log power units; see the module documentation).
#[derive(Clone, Debug, PartialEq)]
pub struct EnvFeat {
    /// Seconds of envelope used.
    pub window_s: f64,
    /// High minus low level.
    pub contrast: f64,
    /// Share of the time above the threshold.
    pub duty: f64,
    /// State changes per second.
    pub cross_rate: f64,
    /// Median length (ms) of all, high and low complete states.
    pub med_state_ms: f64,
    pub med_high_ms: f64,
    pub med_low_ms: f64,
    /// Share of complete states shorter than one dit at the channel's speed.
    pub frac_short_dit: Option<f64>,
    /// Share of complete high states shorter than 30 ms.
    pub frac_high_lt30: f64,
    /// Longest high state in seconds.
    pub longest_high_s: f64,
    /// Complete high states.
    pub n_high: usize,
    /// Ratio of the two clusters (2-means of the log lengths of high states) and their
    /// separation in units of the within-cluster spread.
    pub dd_ratio: Option<f64>,
    pub dd_sep: Option<f64>,
    /// Best share of high states within +-0.3 (log) of d or 3d over a grid of d.
    pub fit13: Option<f64>,
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    sorted[((sorted.len() - 1) as f64 * p).floor() as usize]
}

fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Features of one envelope (`lvl`: level of every 4 ms frame), skipping the first
/// [`SKIP_S`] and using at most `horizon_s` after that; `None` when less than [`MIN_WINDOW_S`]
/// remain. `wpm` is the channel's speed estimate (a dit is `1.2 / wpm` s).
pub fn env_features(lvl: &[f32], wpm: Option<f64>, horizon_s: f64) -> Option<EnvFeat> {
    let skip = (SKIP_S / FRAME_S) as usize;
    let end = if horizon_s.is_finite() {
        lvl.len().min(skip + (horizon_s / FRAME_S) as usize)
    } else {
        lvl.len()
    };
    if end <= skip || ((end - skip) as f64) * FRAME_S < MIN_WINDOW_S {
        return None;
    }
    let x: Vec<f64> = lvl[skip..end].iter().map(|&v| f64::from(v)).collect();
    let window_s = x.len() as f64 * FRAME_S;
    let mut sorted = x.clone();
    sorted.sort_by(f64::total_cmp);
    let lo = percentile(&sorted, LO_PCT);
    let hi = percentile(&sorted, HI_PCT);
    let contrast = hi - lo;
    // runs of (high, frames)
    let mut runs: Vec<(bool, usize)> = Vec::new();
    if contrast >= MIN_CONTRAST {
        let (t_off, t_on) = (lo + HYST.0 * contrast, lo + HYST.1 * contrast);
        let mut state = false;
        for &v in &x {
            let next = if state { v >= t_off } else { v > t_on };
            match runs.last_mut() {
                Some(r) if next == state => r.1 += 1,
                _ => runs.push((next, 1)),
            }
            state = next;
        }
    } else {
        runs.push((false, x.len()));
    }
    let high_frames: usize = runs.iter().filter(|r| r.0).map(|r| r.1).sum();
    let changes = runs.len().saturating_sub(1);
    let longest = runs.iter().filter(|r| r.0).map(|r| r.1).max().unwrap_or(0);
    let complete: &[(bool, usize)] = if runs.len() >= 3 {
        &runs[1..runs.len() - 1]
    } else {
        &[]
    };
    let ms = |f: usize| f as f64 * FRAME_S * 1000.0;
    let mut all: Vec<f64> = complete.iter().map(|r| ms(r.1)).collect();
    let mut high: Vec<f64> = complete.iter().filter(|r| r.0).map(|r| ms(r.1)).collect();
    let mut low: Vec<f64> = complete.iter().filter(|r| !r.0).map(|r| ms(r.1)).collect();
    let dit_ms = wpm.filter(|w| *w > 1.0).map(|w| 1200.0 / w);
    let frac_short_dit = dit_ms
        .filter(|_| !all.is_empty())
        .map(|d| all.iter().filter(|&&l| l < d).count() as f64 / all.len() as f64);
    let frac_high_lt30 = if high.is_empty() {
        0.0
    } else {
        high.iter().filter(|&&l| l < 30.0).count() as f64 / high.len() as f64
    };
    let n_high = high.len();
    let logs: Vec<f64> = complete
        .iter()
        .filter(|r| r.0 && r.1 >= DD_MIN_FRAMES)
        .map(|r| ms(r.1).ln())
        .collect();
    let (dd_ratio, dd_sep, fit13) = dit_dah(&logs);
    Some(EnvFeat {
        window_s,
        contrast,
        duty: high_frames as f64 / x.len() as f64,
        cross_rate: changes as f64 / window_s,
        med_state_ms: median(&mut all),
        med_high_ms: median(&mut high),
        med_low_ms: median(&mut low),
        frac_short_dit,
        frac_high_lt30,
        longest_high_s: longest as f64 * FRAME_S,
        n_high,
        dd_ratio,
        dd_sep,
        fit13,
    })
}

/// (cluster ratio, separation, best 1:3 fit) of the natural logs of high-state lengths in ms;
/// all `None` with fewer than [`DD_MIN_STATES`] values (or a degenerate clustering for the first two).
fn dit_dah(logs: &[f64]) -> (Option<f64>, Option<f64>, Option<f64>) {
    if logs.len() < DD_MIN_STATES {
        return (None, None, None);
    }
    let mut s = logs.to_vec();
    s.sort_by(f64::total_cmp);
    let (mut c1, mut c2) = (percentile(&s, 0.25), percentile(&s, 0.75));
    let mut ok = false;
    for _ in 0..30 {
        let (mut a, mut na, mut b, mut nb) = (0.0, 0usize, 0.0, 0usize);
        for &v in logs {
            if (v - c1).abs() <= (v - c2).abs() {
                a += v;
                na += 1;
            } else {
                b += v;
                nb += 1;
            }
        }
        if na == 0 || nb == 0 {
            ok = false;
            break;
        }
        ok = true;
        let (n1, n2) = (a / na as f64, b / nb as f64);
        if (n1 - c1).abs() < 1e-12 && (n2 - c2).abs() < 1e-12 {
            break;
        }
        c1 = n1;
        c2 = n2;
    }
    let mut ratio_sep = (None, None);
    if ok && c2 > c1 {
        let var = logs
            .iter()
            .map(|&v| {
                let c = if (v - c1).abs() <= (v - c2).abs() {
                    c1
                } else {
                    c2
                };
                (v - c).powi(2)
            })
            .sum::<f64>()
            / logs.len() as f64;
        let sep = ((c2 - c1) / var.sqrt().max(0.02)).min(99.0);
        ratio_sep = (Some((c2 - c1).exp()), Some(sep));
    }
    let mut best = 0.0f64;
    for k in 0..20 {
        let d = (25.0f64.ln()) + (160.0f64 / 25.0).ln() * f64::from(k) / 19.0;
        let share = logs
            .iter()
            .filter(|&&v| (v - d).abs() < 0.3 || (v - d - 3.0f64.ln()).abs() < 0.3)
            .count() as f64
            / logs.len() as f64;
        best = best.max(share);
    }
    (ratio_sep.0, ratio_sep.1, Some(best))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(on_ms: &[(f64, f64)], total_s: f64, lo: f32, hi: f32) -> Vec<f32> {
        let n = (total_s / FRAME_S) as usize;
        (0..n)
            .map(|i| {
                let t = i as f64 * FRAME_S * 1000.0;
                if on_ms.iter().any(|&(a, b)| t >= a && t < b) {
                    hi
                } else {
                    lo
                }
            })
            .collect()
    }

    /// A keyed envelope of `chars` repetitions of "dit dah dit" at `dit_ms`.
    fn keyed(dit_ms: f64, total_s: f64) -> Vec<f32> {
        let mut on = Vec::new();
        let mut t = 2500.0;
        while t < total_s * 1000.0 - 1000.0 {
            for (len, gap) in [(1.0, 1.0), (3.0, 1.0), (1.0, 3.0)] {
                on.push((t, t + len * dit_ms));
                t += (len + gap) * dit_ms;
            }
        }
        env(&on, total_s, 0.5, 9.0)
    }

    #[test]
    fn keyed_envelope_has_a_one_to_three_structure_and_half_duty() {
        let e = env_features(&keyed(60.0, 40.0), Some(20.0), f64::INFINITY).expect("features");
        assert!((e.duty - 0.45).abs() < 0.1, "duty {}", e.duty);
        assert!((e.med_high_ms - 60.0).abs() <= 8.0, "{}", e.med_high_ms);
        let r = e.dd_ratio.expect("ratio");
        assert!((r - 3.0).abs() < 0.3, "ratio {r}");
        assert!(e.dd_sep.expect("sep") > 5.0);
        assert!(e.fit13.expect("fit") > 0.95);
        // a dit at 20 WPM is 60 ms: no state is shorter
        assert!(e.frac_short_dit.expect("short") < 0.05);
        assert!(e.longest_high_s < 0.3);
    }

    #[test]
    fn telegraph_like_envelope_has_a_low_duty_and_many_short_states() {
        // a 20 ms burst every 300 ms plus one 3 s high state
        let mut on: Vec<(f64, f64)> = (0..120)
            .map(|k| (3000.0 + 300.0 * f64::from(k), 3020.0 + 300.0 * f64::from(k)))
            .collect();
        on.push((20000.0, 23000.0));
        let e =
            env_features(&env(&on, 40.0, 0.5, 9.0), Some(30.0), f64::INFINITY).expect("features");
        assert!(e.duty < 0.25, "duty {}", e.duty);
        assert!((e.med_high_ms - 20.0).abs() <= 4.0, "{}", e.med_high_ms);
        assert!(e.frac_high_lt30 > 0.9);
        assert!((e.longest_high_s - 3.0).abs() < 0.05);
        assert!((e.cross_rate - 6.7).abs() < 1.5, "{}", e.cross_rate);
    }

    #[test]
    fn short_or_flat_envelopes_are_handled() {
        // under 6 s after the 2 s skip
        assert!(env_features(&keyed(60.0, 7.0), None, f64::INFINITY).is_none());
        // flat: one state, no structure, no panic
        let flat = vec![0.5f32; 250 * 20];
        let e = env_features(&flat, None, f64::INFINITY).expect("features");
        assert_eq!((e.duty, e.cross_rate, e.n_high), (0.0, 0.0, 0));
        assert!(e.dd_ratio.is_none() && e.fit13.is_none() && e.frac_short_dit.is_none());
        // a horizon cuts the window
        let h = env_features(&keyed(60.0, 40.0), None, 10.0).expect("features");
        assert!((h.window_s - 10.0).abs() < 0.01);
    }
}
