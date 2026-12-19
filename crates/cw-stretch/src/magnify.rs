//! The sound of a selection of the waterfall (M50, T50.7): the part of the monitor buffer is cut out, filtered to the band of the
//! selection, played at a tone of the listener's choice and stretched in time.
//!
//! The band-pass is a zero-phase FIR (a Hamming-windowed sinc, symmetric, so the sound is not moved in time and the timing of the
//! keying stays where it was). The same filtered clip is what the re-reading decodes. Everything here is deterministic arithmetic with
//! `f64` accumulation: the program and the page (through `cw-web`) run this one code, so the same clip gives the same bits.

use crate::shift::{ToneShifter, MAX_STATION_HZ, MIN_STATION_HZ};
use crate::{Stretcher, RATE};
use std::f64::consts::PI;

/// The fade at both ends of the played sound, samples (10 ms).
pub const FADE: usize = 80;
/// The fewest taps of the band-pass.
pub const MIN_TAPS: usize = 201;
/// The most taps of the band-pass.
pub const MAX_TAPS: usize = 1001;

/// The odd number of taps for a band `width_hz` wide: a narrower band needs a longer filter (about 3.3 / width seconds).
pub fn taps_for(width_hz: f64) -> usize {
    let w = if width_hz.is_finite() {
        width_hz.max(1.0)
    } else {
        1.0
    };
    let n = (26_400.0 / w).round() as usize;
    let n = n.clamp(MIN_TAPS, MAX_TAPS);
    n | 1
}

/// The taps of the zero-phase band-pass `f_lo`..`f_hi` Hz (the gain at the centre of the band is 1).
pub fn band_taps(f_lo: f64, f_hi: f64) -> Vec<f64> {
    let nyq = f64::from(RATE) / 2.0;
    let lo = f_lo.clamp(0.0, nyq);
    let hi = f_hi.clamp(lo, nyq);
    let n = taps_for(hi - lo);
    let m = (n - 1) / 2;
    let fs = f64::from(RATE);
    let sinc = |fc: f64, k: f64| {
        if k == 0.0 {
            2.0 * fc / fs
        } else {
            (2.0 * PI * fc * k / fs).sin() / (PI * k)
        }
    };
    let mut h: Vec<f64> = (0..n)
        .map(|i| {
            let k = i as f64 - m as f64;
            let win = 0.54 - 0.46 * (2.0 * PI * i as f64 / (n - 1) as f64).cos();
            (sinc(hi, k) - sinc(lo, k)) * win
        })
        .collect();
    // gain 1 at the centre of the band
    let c = 0.5 * (lo + hi);
    let g: f64 = h
        .iter()
        .enumerate()
        .map(|(i, v)| v * (2.0 * PI * c * (i as f64 - m as f64) / fs).cos())
        .sum();
    if g.abs() > 1e-12 {
        h.iter_mut().for_each(|v| *v /= g);
    }
    h
}

/// Filters `x` to the band `f_lo`..`f_hi` Hz without moving it in time (the edges are taken as silence).
pub fn band_pass(x: &[f32], f_lo: f64, f_hi: f64) -> Vec<f32> {
    let h = band_taps(f_lo, f_hi);
    let m = (h.len() - 1) / 2;
    let n = x.len();
    (0..n)
        .map(|i| {
            let k0 = i.saturating_sub(m);
            let k1 = (i + m + 1).min(n);
            let mut acc = 0.0f64;
            for (k, xv) in x.iter().enumerate().take(k1).skip(k0) {
                acc += f64::from(*xv) * h[m + i - k];
            }
            acc as f32
        })
        .collect()
}

/// What [`render`] makes of a clip.
#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
    /// The whole clip, filtered to the band (what the re-reading decodes; the selection is `lead..lead + len` of it).
    pub filtered: Vec<f32>,
    /// The selection played: tone moved, stretched, faded.
    pub play: Vec<f32>,
}

/// Makes the sound of a selection. `clip` holds the selection with a margin before it (`lead` samples) and after it; `len` is the
/// length of the selection. The band is `f_lo`..`f_hi` Hz; `tone` is the pitch to play (`None`: the band as it is); `speed` is the
/// speed of the replay (1 = as it was, 0.5 = twice as long).
pub fn render(
    clip: &[f32],
    lead: usize,
    len: usize,
    f_lo: f64,
    f_hi: f64,
    tone: Option<f64>,
    speed: f64,
) -> Rendered {
    let filtered = band_pass(clip, f_lo, f_hi);
    let a = lead.min(filtered.len());
    let b = (lead + len).min(filtered.len());
    let mut seg: Vec<f32> = filtered[a..b].to_vec();
    let centre = 0.5 * (f_lo + f_hi);
    let mut sh = ToneShifter::new();
    if (MIN_STATION_HZ..=MAX_STATION_HZ).contains(&centre) {
        sh.set_station(Some(centre));
        sh.set_target(tone);
    }
    if sh.active() {
        let d = sh.delay_samples();
        seg.extend(std::iter::repeat_n(0.0f32, d));
        sh.process(&mut seg);
        seg.drain(..d.min(seg.len()));
    }
    let mut st = Stretcher::new(speed, 0);
    let mut play = Vec::with_capacity((seg.len() as f64 / speed.max(0.2)) as usize + 400);
    st.push(&seg, &mut play);
    st.finish(&mut play);
    let want = (seg.len() as f64 / st.speed()).round() as usize;
    play.truncate(want);
    let f = FADE.min(play.len() / 2);
    for i in 0..f {
        let g = i as f32 / f as f32;
        play[i] *= g;
        let j = play.len() - 1 - i;
        play[j] *= g;
    }
    Rendered { filtered, play }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn tone(hz: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (2.0 * PI * hz * i as f64 / 8000.0).sin() as f32)
            .collect()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    #[test]
    fn taps_are_odd_and_clamped() {
        for w in [1.0, 40.0, 100.0, 1000.0, f64::NAN] {
            let n = taps_for(w);
            assert!(n % 2 == 1 && (MIN_TAPS..=MAX_TAPS).contains(&n));
        }
        assert!(taps_for(40.0) > taps_for(400.0));
    }

    #[test]
    fn the_band_keeps_the_centre_and_rejects_a_neighbour() {
        let n = 8000;
        let inside = band_pass(&tone(700.0, n), 650.0, 750.0);
        let outside = band_pass(&tone(850.0, n), 650.0, 750.0);
        let mid = 2000..6000;
        let loss = 20.0 * (rms(&inside[mid.clone()]) / rms(&tone(700.0, n)[mid.clone()])).log10();
        let rej = 20.0 * (rms(&tone(850.0, n)[mid.clone()]) / rms(&outside[mid])).log10();
        assert!(loss.abs() <= 1.0, "passband {loss} dB");
        assert!(rej >= 35.0, "rejection {rej} dB");
    }

    #[test]
    fn the_filter_does_not_move_the_keying() {
        let n = 8000;
        let mut x = tone(700.0, n);
        for (i, v) in x.iter_mut().enumerate() {
            if !(3000..5000).contains(&i) {
                *v = 0.0;
            }
        }
        let y = band_pass(&x, 600.0, 800.0);
        let env = |s: &[f32], from_end: bool| {
            let thr = 0.5 * s.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            let it: Vec<usize> = (0..s.len()).filter(|&i| s[i].abs() > thr).collect();
            if from_end {
                *it.last().unwrap()
            } else {
                it[0]
            }
        };
        assert!((env(&y, false) as i64 - env(&x, false) as i64).abs() <= 80);
        assert!((env(&y, true) as i64 - env(&x, true) as i64).abs() <= 80);
    }

    #[test]
    fn the_length_follows_the_speed_and_the_result_is_deterministic() {
        let clip = tone(700.0, 8000 * 5);
        let (lead, len) = (2400, 8000 * 4);
        for (sp, k) in [
            (1.0, 1.0),
            (0.75, 1.0 / 0.75),
            (0.5, 2.0),
            (0.35, 1.0 / 0.35),
        ] {
            let a = render(&clip, lead, len, 600.0, 800.0, Some(600.0), sp);
            let b = render(&clip, lead, len, 600.0, 800.0, Some(600.0), sp);
            assert_eq!(a, b);
            let want = len as f64 * k;
            assert!(
                (a.play.len() as f64 / want - 1.0).abs() <= 0.02,
                "{sp}: {}",
                a.play.len()
            );
        }
    }

    #[test]
    fn a_selection_outside_the_clip_is_cut_not_a_panic() {
        let r = render(&tone(700.0, 100), 50, 1000, 600.0, 800.0, None, 1.0);
        assert_eq!(r.filtered.len(), 100);
        let r = render(&[], 0, 0, 600.0, 800.0, None, 1.0);
        assert!(r.play.is_empty());
    }

    #[test]
    fn the_render_of_ten_seconds_at_35_percent_is_fast() {
        let clip = tone(700.0, 8000 * 11);
        let t = std::time::Instant::now();
        let r = render(&clip, 2400, 80_000, 650.0, 750.0, Some(600.0), 0.35);
        let s = t.elapsed().as_secs_f64();
        assert!(!r.play.is_empty());
        // the release build does it in well under 0.5 s; a debug build is allowed 20 times that
        let limit = if cfg!(debug_assertions) { 10.0 } else { 0.5 };
        assert!(s < limit, "{s} s");
    }
}
