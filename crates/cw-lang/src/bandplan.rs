//! The CW and narrow-band segments of the amateur bands from 160 m to 10 m and the frequencies that are kept free of a CQ (FUNC4.2).
//!
//! Source: "IARU Region 1 HF Band Plan, Effective from 16 OCT 2020",
//! <https://www.iaru-r1.org/wp-content/uploads/2021/06/hf_r1_bandplan.pdf>, read on 2026-12-23. The plan is a recommendation; the
//! licence and the law of the country of the operator come first. 60 m is left out (`docs/QUESTIONS.md`, "FUNC4.2").

/// What a segment is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// CW only.
    Cw,
    /// Narrow-band modes and digimodes: RTTY has its place here.
    Narrow,
    /// The same with automatically controlled data stations.
    NarrowAuto,
    /// Beacons only: nobody transmits here.
    Beacons,
}

/// A segment of a band, kHz.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    /// Lower edge, kHz.
    pub lo_khz: f64,
    /// Upper edge, kHz.
    pub hi_khz: f64,
    /// What it is for.
    pub usage: Use,
}

/// What meets at a centre of activity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Centre {
    /// Low power.
    Qrp,
    /// Slow sending.
    Qrs,
}

/// A band: its segments for CW and narrow-band modes (the rest of it is for all modes) and its centres of CW activity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    /// Name, for example `20m`.
    pub name: &'static str,
    /// Lower edge, kHz.
    pub lo_khz: f64,
    /// Upper edge, kHz.
    pub hi_khz: f64,
    /// Whether contests take place on it (not on 30, 17 and 12 m).
    pub contests: bool,
    /// Segments in ascending order.
    pub segments: &'static [Segment],
    /// Centres of CW activity, kHz.
    pub centres: &'static [(f64, Centre)],
}

/// No CQ is proposed this near to a centre of activity, Hz (the plan gives no width).
pub const CENTRE_GUARD_HZ: f64 = 1000.0;
/// Smallest distance of a proposed CQ from the edge of the CW segment, Hz: half of the 200 Hz the plan allows there.
pub const EDGE_GUARD_HZ: f64 = 100.0;

const fn s(lo_khz: f64, hi_khz: f64, usage: Use) -> Segment {
    Segment {
        lo_khz,
        hi_khz,
        usage,
    }
}

use Centre::{Qrp, Qrs};
use Use::{Beacons, Cw, Narrow, NarrowAuto};

/// The bands from 160 m to 10 m.
pub const BANDS: [Band; 9] = [
    Band {
        name: "160m",
        lo_khz: 1810.0,
        hi_khz: 2000.0,
        contests: true,
        segments: &[s(1810.0, 1838.0, Cw), s(1838.0, 1843.0, Narrow)],
        centres: &[(1836.0, Qrp)],
    },
    Band {
        name: "80m",
        lo_khz: 3500.0,
        hi_khz: 3800.0,
        contests: true,
        segments: &[
            s(3500.0, 3570.0, Cw),
            s(3570.0, 3590.0, Narrow),
            s(3590.0, 3620.0, NarrowAuto),
        ],
        centres: &[(3555.0, Qrs), (3560.0, Qrp)],
    },
    Band {
        name: "40m",
        lo_khz: 7000.0,
        hi_khz: 7200.0,
        contests: true,
        segments: &[
            s(7000.0, 7040.0, Cw),
            s(7040.0, 7047.0, Narrow),
            s(7047.0, 7053.0, NarrowAuto),
            s(7053.0, 7060.0, Narrow),
        ],
        centres: &[(7030.0, Qrp)],
    },
    Band {
        name: "30m",
        lo_khz: 10_100.0,
        hi_khz: 10_150.0,
        contests: false,
        segments: &[s(10_100.0, 10_130.0, Cw), s(10_130.0, 10_150.0, Narrow)],
        centres: &[(10_116.0, Qrp)],
    },
    Band {
        name: "20m",
        lo_khz: 14_000.0,
        hi_khz: 14_350.0,
        contests: true,
        segments: &[
            s(14_000.0, 14_070.0, Cw),
            s(14_070.0, 14_089.0, Narrow),
            s(14_089.0, 14_099.0, NarrowAuto),
            s(14_099.0, 14_101.0, Beacons),
            s(14_101.0, 14_112.0, NarrowAuto),
        ],
        centres: &[(14_055.0, Qrs), (14_060.0, Qrp)],
    },
    Band {
        name: "17m",
        lo_khz: 18_068.0,
        hi_khz: 18_168.0,
        contests: false,
        segments: &[
            s(18_068.0, 18_095.0, Cw),
            s(18_095.0, 18_105.0, Narrow),
            s(18_105.0, 18_109.0, NarrowAuto),
            s(18_109.0, 18_111.0, Beacons),
            s(18_111.0, 18_120.0, NarrowAuto),
        ],
        centres: &[(18_086.0, Qrp)],
    },
    Band {
        name: "15m",
        lo_khz: 21_000.0,
        hi_khz: 21_450.0,
        contests: true,
        segments: &[
            s(21_000.0, 21_070.0, Cw),
            s(21_070.0, 21_090.0, Narrow),
            s(21_090.0, 21_120.0, NarrowAuto),
            s(21_120.0, 21_149.0, Narrow),
            s(21_149.0, 21_151.0, Beacons),
        ],
        centres: &[(21_055.0, Qrs), (21_060.0, Qrp)],
    },
    Band {
        name: "12m",
        lo_khz: 24_890.0,
        hi_khz: 24_990.0,
        contests: false,
        segments: &[
            s(24_890.0, 24_915.0, Cw),
            s(24_915.0, 24_925.0, Narrow),
            s(24_925.0, 24_929.0, NarrowAuto),
            s(24_929.0, 24_931.0, Beacons),
            s(24_931.0, 24_940.0, NarrowAuto),
        ],
        centres: &[(24_906.0, Qrp)],
    },
    Band {
        name: "10m",
        lo_khz: 28_000.0,
        hi_khz: 29_700.0,
        contests: true,
        segments: &[
            s(28_000.0, 28_070.0, Cw),
            s(28_070.0, 28_120.0, Narrow),
            s(28_120.0, 28_150.0, NarrowAuto),
            s(28_150.0, 28_190.0, Narrow),
            s(28_190.0, 28_225.0, Beacons),
        ],
        centres: &[(28_055.0, Qrs), (28_060.0, Qrp)],
    },
];

/// The band `hz` lies in.
pub fn band_at(hz: f64) -> Option<&'static Band> {
    let khz = hz / 1000.0;
    BANDS.iter().find(|b| khz >= b.lo_khz && khz <= b.hi_khz)
}

/// The segment `hz` lies in; `None` outside of the bands and where a band is for all modes. An edge belongs to the upper segment.
pub fn segment_at(hz: f64) -> Option<&'static Segment> {
    let khz = hz / 1000.0;
    band_at(hz)?
        .segments
        .iter()
        .find(|s| khz >= s.lo_khz && khz < s.hi_khz)
}

/// The parts of `lo_hz..=hi_hz` where a CQ in CW may be proposed: the CW segments without their edges, the centres of activity and the
/// ranges `skip` of the operator (Hz; the order of the two ends does not matter). Ascending, without overlaps.
pub fn cq_ranges(lo_hz: f64, hi_hz: f64, skip: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for b in &BANDS {
        for seg in b.segments.iter().filter(|s| s.usage == Cw) {
            let lo = (seg.lo_khz * 1000.0 + EDGE_GUARD_HZ).max(lo_hz);
            let hi = (seg.hi_khz * 1000.0 - EDGE_GUARD_HZ).min(hi_hz);
            let mut closed: Vec<(f64, f64)> = b
                .centres
                .iter()
                .map(|c| c.0 * 1000.0)
                .map(|c| (c - CENTRE_GUARD_HZ, c + CENTRE_GUARD_HZ))
                .chain(skip.iter().map(|r| (r.0.min(r.1), r.0.max(r.1))))
                .filter(|r| r.1 > lo && r.0 < hi)
                .collect();
            closed.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut from = lo;
            for (a, z) in closed {
                if a > from {
                    out.push((from, a));
                }
                from = from.max(z);
            }
            if from < hi {
                out.push((from, hi));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cqplace::QuietPlaces;

    #[test]
    fn the_table_is_in_order_and_inside_its_bands() {
        for w in BANDS.windows(2) {
            assert!(w[0].hi_khz < w[1].lo_khz);
        }
        for b in &BANDS {
            assert!((b.segments[0].lo_khz - b.lo_khz).abs() < 1e-9 && b.segments[0].usage == Cw);
            for w in b.segments.windows(2) {
                assert!((w[0].hi_khz - w[1].lo_khz).abs() < 1e-9, "{}", b.name);
            }
            assert!(b.segments.iter().all(|s| s.lo_khz < s.hi_khz));
            assert!(b.segments[b.segments.len() - 1].hi_khz <= b.hi_khz);
            for c in b.centres {
                assert_eq!(segment_at(c.0 * 1000.0).map(|s| s.usage), Some(Cw));
            }
        }
        let quiet: Vec<&str> = BANDS
            .iter()
            .filter(|b| !b.contests)
            .map(|b| b.name)
            .collect();
        assert_eq!(quiet, ["30m", "17m", "12m"]);
    }

    #[test]
    fn a_frequency_has_its_band_and_segment() {
        let u = |hz: f64| segment_at(hz).map(|s| s.usage);
        assert_eq!(band_at(14_100_000.0).map(|b| b.name), Some("20m"));
        assert!(band_at(14_400_000.0).is_none() && band_at(f64::NAN).is_none());
        assert_eq!(u(14_100_000.0), Some(Beacons));
        assert_eq!(u(7_039_999.0), Some(Cw));
        assert_eq!(u(7_040_000.0), Some(Narrow));
        assert_eq!(u(14_095_000.0), Some(NarrowAuto));
        assert_eq!(u(14_200_000.0), None);
        assert_eq!(u(5_352_000.0), None);
    }

    #[test]
    fn centres_edges_and_own_ranges_are_cut_out() {
        let r = cq_ranges(0.0, 7_500_000.0, &[(7_010_000.0, 7_005_000.0)]);
        let forty: Vec<(f64, f64)> = r.into_iter().filter(|r| r.0 > 7e6).collect();
        let want = [
            (7_000_100.0, 7_005_000.0),
            (7_010_000.0, 7_029_000.0),
            (7_031_000.0, 7_039_900.0),
        ];
        assert_eq!(forty.len(), want.len());
        for (a, b) in forty.iter().zip(want) {
            assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6);
        }
        assert!(cq_ranges(14_100_000.0, 14_300_000.0, &[]).is_empty());
        assert!(cq_ranges(7_030_000.0, 7_020_000.0, &[]).is_empty());
        assert!(cq_ranges(7_000_000.0, 7_040_000.0, &[(0.0, 1e9)]).is_empty());
    }

    /// Every band with a quiet receiver over the whole of it and beyond: no proposal is outside of the CW segment, near a centre of
    /// activity, on a beacon or in a range of the operator.
    #[test]
    fn no_proposal_lies_outside_of_the_segment_or_on_a_protected_frequency() {
        for b in &BANDS {
            let first = b.lo_khz * 1000.0 - 10_000.0;
            let cols = 4000;
            let mut q = QuietPlaces::new(first, 50.0, cols);
            for _ in 0..13 {
                q.push_row(10.0, &vec![-100.0; cols]);
            }
            let cw = b.segments[0];
            let own = (cw.lo_khz * 1000.0 + 3000.0, cw.lo_khz * 1000.0 + 5000.0);
            let ranges = cq_ranges(first, first + 200_000.0, &[own]);
            let all = q.places(&ranges, first, usize::MAX);
            assert!(all.len() > 20, "{} {}", b.name, all.len());
            for p in &all {
                let f = p.freq_hz;
                assert!(f >= cw.lo_khz * 1000.0 + EDGE_GUARD_HZ - 1e-6);
                assert!(f <= cw.hi_khz * 1000.0 - EDGE_GUARD_HZ + 1e-6);
                assert!(f <= own.0 + 1e-6 || f >= own.1 - 1e-6);
                for c in b.centres {
                    assert!((f - c.0 * 1000.0).abs() >= CENTRE_GUARD_HZ - 1e-6);
                }
            }
        }
    }
}
