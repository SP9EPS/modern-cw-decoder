//! Shares and intervals of the suite.

use super::*;

/// Wilson 95% interval of `k` of `n`.
pub(crate) fn wilson(k: u64, n: u64) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let (kf, nf, z) = (k as f64, n as f64, 1.96f64);
    let p = kf / nf;
    let d = 1.0 + z * z / nf;
    let c = p + z * z / (2.0 * nf);
    let w = z * (p * (1.0 - p) / nf + z * z / (4.0 * nf * nf)).sqrt();
    ((c - w) / d, (c + w) / d)
}

/// `share` with the 95% Wilson interval, e.g. `48.0 [38-58]`.
pub(super) fn share_ci(k: u64, n: u64) -> String {
    if n == 0 {
        return "-".to_string();
    }
    let (lo, hi) = wilson(k, n);
    format!("{} [{:.0}-{:.0}]", share(k, n), 100.0 * lo, 100.0 * hi)
}

pub(super) fn share(k: u64, n: u64) -> String {
    if n == 0 {
        "-".to_string()
    } else {
        pct(k as f64 / n as f64)
    }
}

/// `(k, n)` over the clips for which `f` gives `Some(hit)`.
pub(super) fn count<'a>(
    it: impl Iterator<Item = &'a ClipRes>,
    f: impl Fn(&ClipRes) -> Option<bool>,
) -> (u64, u64) {
    let (mut k, mut n) = (0, 0);
    for r in it {
        if let Some(h) = f(r) {
            n += 1;
            k += u64::from(h);
        }
    }
    (k, n)
}
