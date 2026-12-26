//! The map of the Radar card (M66, T66.3): the choice of the frequency range and the stacking of the pins, shared by the program and
//! the page so that both draw the same map. Pure geometry: no drawing, no state.

use crate::radar::{RadarMode, RadarRow};
use crate::sap::QueueView;

/// The range is rounded out to a multiple of this many Hz (D4).
pub const RANGE_STEP_HZ: f64 = 100.0;
/// The narrowest range, Hz (D4): a single station does not fill the strip.
pub const RANGE_MIN_HZ: f64 = 600.0;
/// The range of an empty Radar when there is no waterfall window to follow, Hz.
pub const RANGE_DEFAULT: (f64, f64) = (400.0, 1600.0);
/// The vertical distance of two stacked pins, px.
pub const PIN_STEP_PX: f64 = 28.0;
/// The width of a pin the stacking keeps clear, px.
pub const PIN_WIDTH_PX: f64 = 30.0;

/// The range of the map, Hz: fitted to the stations (rounded out to [`RANGE_STEP_HZ`], at least [`RANGE_MIN_HZ`] wide); with no
/// stations, `window` (the waterfall window) or [`RANGE_DEFAULT`]. The range always holds every station.
pub fn map_range(freqs: &[f64], window: Option<(f64, f64)>) -> (f64, f64) {
    let mut it = freqs.iter().copied().filter(|f| f.is_finite());
    let Some(first) = it.next() else {
        return window.filter(|w| w.1 > w.0).unwrap_or(RANGE_DEFAULT);
    };
    let (lo, hi) = it.fold((first, first), |(a, b), f| (a.min(f), b.max(f)));
    let mut lo = (lo / RANGE_STEP_HZ).floor() * RANGE_STEP_HZ;
    let mut hi = (hi / RANGE_STEP_HZ).ceil() * RANGE_STEP_HZ;
    if hi - lo < RANGE_MIN_HZ {
        let mid = (lo + hi) / 2.0;
        lo = ((mid - RANGE_MIN_HZ / 2.0) / RANGE_STEP_HZ).floor() * RANGE_STEP_HZ;
        hi = lo + RANGE_MIN_HZ;
        if hi < (lo + hi) / 2.0 || freqs.iter().any(|&f| f > hi) {
            hi += RANGE_STEP_HZ;
        }
    }
    if lo < 0.0 {
        hi -= lo;
        lo = 0.0;
    }
    (lo, hi)
}

/// The position of a frequency on the strip, 0 to 1 (clamped).
pub fn pin_x(freq: f64, range: (f64, f64)) -> f64 {
    let span = range.1 - range.0;
    if span <= 0.0 {
        return 0.5;
    }
    ((freq - range.0) / span).clamp(0.0, 1.0)
}

/// The level of every pin (0 is the lowest): the lowest level where the pin does not touch a pin already placed, in the given order
/// (so the better stations come first). `width_px` is the width of the strip; two pins on one level are at least [`PIN_WIDTH_PX`]
/// apart. The height of a level is [`PIN_STEP_PX`].
pub fn pin_levels(xs: &[f64], width_px: f64) -> Vec<usize> {
    let mut placed: Vec<Vec<f64>> = Vec::new();
    let mut out = Vec::with_capacity(xs.len());
    for &x in xs {
        let px = x * width_px;
        let level = placed
            .iter()
            .position(|l| l.iter().all(|&p| (p - px).abs() >= PIN_WIDTH_PX))
            .unwrap_or(placed.len());
        if level == placed.len() {
            placed.push(Vec::new());
        }
        placed[level].push(px);
        out.push(level);
    }
    out
}

/// The height of the strip for the given levels, px (at least one level).
pub fn strip_height(levels: &[usize]) -> f64 {
    (levels.iter().copied().max().unwrap_or(0) + 1) as f64 * PIN_STEP_PX
}

/// The station the details card shows: the focus (a pin clicked outside the queue) while that station is still a row, else the
/// selected one of the queue, else none.
pub fn detail_station(rows: &[RadarRow], queue: &QueueView, focus: Option<u32>) -> Option<u32> {
    let has = |c: u32| rows.iter().any(|r| r.channel == c);
    focus
        .filter(|&c| has(c))
        .or(queue.selected.filter(|&c| has(c)))
}

/// Whether the row is drawn on the map: every row with a pitch (CW and RTTY on equal terms).
pub fn on_map(r: &RadarRow) -> bool {
    matches!(r.mode, RadarMode::Cw | RadarMode::Rtty) && r.freq_hz.is_finite()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cluster() -> Vec<f64> {
        // eight CW stations close together and an RTTY one far up
        vec![
            702.0, 710.0, 718.0, 731.0, 745.0, 760.0, 802.0, 815.0, 2210.0,
        ]
    }

    #[test]
    fn the_range_holds_every_station_and_is_rounded() {
        let f = cluster();
        let (lo, hi) = map_range(&f, None);
        assert!((lo - 700.0).abs() < 1e-9 && (hi - 2300.0).abs() < 1e-9);
        assert!(f.iter().all(|&x| x >= lo && x <= hi));
    }

    #[test]
    fn a_single_station_gets_the_minimum_width() {
        let (lo, hi) = map_range(&[650.0], None);
        assert!((hi - lo - RANGE_MIN_HZ).abs() < 1e-9, "{lo} {hi}");
        assert!(lo <= 650.0 && 650.0 <= hi);
        let (lo, hi) = map_range(&[700.0], None);
        assert!(lo <= 700.0 && 700.0 <= hi && hi - lo >= RANGE_MIN_HZ);
    }

    #[test]
    fn an_empty_radar_follows_the_window_or_the_default() {
        assert_eq!(map_range(&[], Some((300.0, 1100.0))), (300.0, 1100.0));
        assert_eq!(map_range(&[], None), RANGE_DEFAULT);
        assert_eq!(map_range(&[], Some((5.0, 5.0))), RANGE_DEFAULT);
    }

    #[test]
    fn a_dense_cluster_of_nine_stations_does_not_overlap() {
        let f = cluster();
        let range = map_range(&f, None);
        let w = 600.0;
        let xs: Vec<f64> = f.iter().map(|&h| pin_x(h, range)).collect();
        let lv = pin_levels(&xs, w);
        assert_eq!(lv.len(), 9);
        for i in 0..9 {
            for j in (i + 1)..9 {
                if lv[i] == lv[j] {
                    assert!((xs[i] - xs[j]).abs() * w >= PIN_WIDTH_PX, "{i} {j}");
                }
            }
        }
        // the far RTTY pin sits on the lowest level, the first pin is always there
        assert_eq!(lv[0], 0);
        assert_eq!(lv[8], 0);
        // the cluster needs several levels but never more than one per station
        assert!(*lv.iter().max().unwrap_or(&0) >= 2 && *lv.iter().max().unwrap_or(&0) < 9);
        assert!(
            (strip_height(&lv) - (*lv.iter().max().unwrap_or(&0) + 1) as f64 * PIN_STEP_PX).abs()
                < 1e-9
        );
    }

    #[test]
    fn the_lowest_free_level_is_reused() {
        // 0 and 1 collide, 2 is far: it goes back to level 0
        let lv = pin_levels(&[0.0, 0.01, 0.9], 600.0);
        assert_eq!(lv, vec![0, 1, 0]);
    }

    #[test]
    fn the_position_is_clamped() {
        assert!((pin_x(500.0, (400.0, 600.0)) - 0.5).abs() < 1e-9);
        assert_eq!(pin_x(100.0, (400.0, 600.0)), 0.0);
        assert_eq!(pin_x(900.0, (400.0, 600.0)), 1.0);
        assert_eq!(pin_x(1.0, (5.0, 5.0)), 0.5);
    }
}
