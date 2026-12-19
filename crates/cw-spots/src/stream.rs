//! Spots in real time (T41.2b): readings go in as transmissions end, spot lines come out when the
//! publication rule says so. The merging is the batch one (`merge_readings`): the same joining
//! rule (±[`MERGE_MAX_HZ`], [`MERGE_MAX_GAP_S`]) and the same spot values.
//!
//! Memory is bounded: at most [`MAX_OPEN_SPOTS`] open spots (the one idle longest is dropped
//! first) and [`MAX_READINGS_PER_SPOT`] readings per spot (the oldest is dropped first). Nothing
//! here reads a clock or a hash map: the same input in the same order gives the same lines.

use crate::format::SpotLine;
use crate::merge::{spot_of_refs, Reading, Spot, MERGE_MAX_GAP_S, MERGE_MAX_HZ};

/// Open spots kept at once.
pub const MAX_OPEN_SPOTS: usize = 256;
/// Readings kept per open spot.
pub const MAX_READINGS_PER_SPOT: usize = 64;
/// A published callsign is published again after this many seconds *(preliminary, D6)*.
pub const REPUBLISH_S: f64 = 600.0;
/// ... or at once when its frequency moved by at least this many Hz from the published one
/// *(preliminary, D6)*.
pub const REPUBLISH_HZ: f64 = 200.0;

/// When a spot is worth publishing. The default publishes nothing until T41.3 chooses values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PublishRule {
    /// Spots with a lower confidence are not published.
    pub min_confidence: f64,
    /// Spots with fewer independent readings are not published (`u32::MAX`: never).
    pub min_reads: u32,
    /// Only spots of stations that were calling CQ (a merged reading followed a `CQ` or `TEST`).
    pub cq_only: bool,
}

impl Default for PublishRule {
    fn default() -> Self {
        Self {
            min_confidence: 0.0,
            min_reads: u32::MAX,
            cq_only: false,
        }
    }
}

impl PublishRule {
    /// The provisional rule of the product: at least two independent
    /// readings, no confidence limit, CQ or not. Measured on synthetic scenes only; band data decide
    /// the final rule (SPEC, `docs/results/t413-prog-spotow.md`).
    pub fn provisional() -> Self {
        Self {
            min_confidence: 0.0,
            min_reads: 2,
            cq_only: false,
        }
    }

    /// Publishes every spot (for tests and for comparing with the batch result).
    pub fn all() -> Self {
        Self {
            min_confidence: 0.0,
            min_reads: 1,
            cq_only: false,
        }
    }

    fn passes(&self, s: &Spot) -> bool {
        s.n_reads >= self.min_reads
            && s.confidence >= self.min_confidence
            && (!self.cq_only || s.cq)
    }
}

struct Open {
    call: String,
    /// In time order (`t_first`).
    readings: Vec<Reading>,
    /// Sum of `rf_hz` and count of all readings ever joined (the mean the joining rule uses).
    rf_sum: f64,
    count: u64,
    t_last: f64,
    /// Frequency and time of the last publication.
    published: Option<(f64, f64)>,
}

impl Open {
    fn mean(&self) -> f64 {
        self.rf_sum / self.count as f64
    }

    fn spot(&self) -> Spot {
        let rs: Vec<&Reading> = self.readings.iter().collect();
        spot_of_refs(&self.call, &rs)
    }
}

/// A spot that left the stream: the line for the logger and the merged spot it describes.
#[derive(Clone, Debug, PartialEq)]
pub struct Published {
    /// What goes to the logger.
    pub line: SpotLine,
    /// The merged spot at the time (what `--spots-out` writes).
    pub spot: Spot,
}

/// The streaming spot merger.
#[derive(Default)]
pub struct SpotStream {
    rule: PublishRule,
    open: Vec<Open>,
}

impl SpotStream {
    /// A stream with the given publication rule.
    pub fn new(rule: PublishRule) -> Self {
        Self {
            rule,
            open: Vec::new(),
        }
    }

    /// Takes one reading (readings should arrive in the order of their start). Returns the spot
    /// spots to publish now: none, or one (the spot the reading joined or started).
    pub fn push_reading(&mut self, r: Reading) -> Vec<Published> {
        let best = self
            .open
            .iter()
            .enumerate()
            .filter(|(_, g)| {
                g.call == r.call
                    && (r.rf_hz - g.mean()).abs() <= MERGE_MAX_HZ
                    && r.t_first - g.t_last <= MERGE_MAX_GAP_S
            })
            .min_by(|(ia, a), (ib, b)| {
                (r.rf_hz - a.mean())
                    .abs()
                    .total_cmp(&(r.rf_hz - b.mean()).abs())
                    .then(ia.cmp(ib))
            })
            .map(|(i, _)| i);
        let i = match best {
            Some(i) => {
                let g = &mut self.open[i];
                g.rf_sum += r.rf_hz;
                g.count += 1;
                g.t_last = g.t_last.max(r.t_last);
                let at = g.readings.partition_point(|x| x.t_first <= r.t_first);
                g.readings.insert(at, r);
                if g.readings.len() > MAX_READINGS_PER_SPOT {
                    g.readings.remove(0);
                }
                i
            }
            None => {
                if self.open.len() >= MAX_OPEN_SPOTS {
                    if let Some(old) = self
                        .open
                        .iter()
                        .enumerate()
                        .min_by(|(ia, a), (ib, b)| a.t_last.total_cmp(&b.t_last).then(ia.cmp(ib)))
                        .map(|(i, _)| i)
                    {
                        self.open.remove(old);
                    }
                }
                self.open.push(Open {
                    call: r.call.clone(),
                    rf_sum: r.rf_hz,
                    count: 1,
                    t_last: r.t_last,
                    readings: vec![r],
                    published: None,
                });
                self.open.len() - 1
            }
        };
        let g = &self.open[i];
        let spot = g.spot();
        if !self.rule.passes(&spot) {
            return Vec::new();
        }
        let due = match g.published {
            None => true,
            Some((rf, t)) => (spot.rf_hz - rf).abs() >= REPUBLISH_HZ || g.t_last - t >= REPUBLISH_S,
        };
        if !due {
            return Vec::new();
        }
        let line = SpotLine {
            call: spot.call.clone(),
            rf_hz: spot.rf_hz,
            snr_db: Some(spot.snr_db).filter(|v| v.is_finite()),
            wpm: spot.wpm,
            cq: spot.cq,
            rtty: spot.rtty,
        };
        self.open[i].published = Some((spot.rf_hz, self.open[i].t_last));
        vec![Published { line, spot }]
    }

    /// Closes the spots idle for more than [`MERGE_MAX_GAP_S`] before `now_s` (Unix seconds; a
    /// later reading of the callsign starts a new spot). Returns how many were closed.
    pub fn tick(&mut self, now_s: f64) -> usize {
        let before = self.open.len();
        self.open.retain(|g| now_s - g.t_last <= MERGE_MAX_GAP_S);
        before - self.open.len()
    }

    /// The open spots as the batch merge would list them (sorted by `t_first`, `rf_hz`, `call`).
    pub fn open_spots(&self) -> Vec<Spot> {
        let mut v: Vec<Spot> = self.open.iter().map(Open::spot).collect();
        v.sort_by(|a, b| {
            a.t_first
                .total_cmp(&b.t_first)
                .then(a.rf_hz.total_cmp(&b.rf_hz))
                .then_with(|| a.call.cmp(&b.call))
        });
        v
    }

    /// Number of open spots.
    pub fn len(&self) -> usize {
        self.open.len()
    }

    /// `true` when no spot is open.
    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }
}
