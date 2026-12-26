//! Spots in real time (T41.2b): readings go in as transmissions end, spot lines come out when the
//! publication rule says so. The merging is the batch one (`merge_readings`): the same joining
//! rule (±[`MERGE_MAX_HZ`], [`MERGE_MAX_GAP_S`]) and the same spot values.
//!
//! Memory is bounded: at most [`MAX_OPEN_SPOTS`] open spots (the one idle longest is dropped
//! first) and [`MAX_READINGS_PER_SPOT`] readings per spot (the oldest is dropped first); both
//! limits can be raised ([`SpotLimits`], the skimmer). Nothing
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

/// The bounds of a [`SpotStream`]. The default is the product's: [`MAX_OPEN_SPOTS`], [`MAX_READINGS_PER_SPOT`], no span.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpotLimits {
    /// Open spots kept at once.
    pub max_open: usize,
    /// Readings kept per open spot.
    pub max_readings: usize,
    /// A reading that starts more than this many seconds after the first reading of a spot starts a new spot, and
    /// [`SpotStream::tick`] closes such a spot; `None` = a spot lasts as long as it is heard.
    pub max_span_s: Option<f64>,
}

impl Default for SpotLimits {
    fn default() -> Self {
        Self {
            max_open: MAX_OPEN_SPOTS,
            max_readings: MAX_READINGS_PER_SPOT,
            max_span_s: None,
        }
    }
}

/// How long after the end of its span [`SpotStream::tick`] still keeps a spot: a reading is made when its transmission ends,
/// so it may arrive after a later time was seen.
pub const SPAN_SLACK_S: f64 = 60.0;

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
    /// Start of the first reading ever joined (readings may be dropped from the list).
    t_start: f64,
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
    limits: SpotLimits,
    /// `Some` = the spots that leave the stream are kept for [`SpotStream::take_closed`].
    closed: Option<Vec<Spot>>,
    open: Vec<Open>,
}

impl SpotStream {
    /// A stream with the given publication rule.
    pub fn new(rule: PublishRule) -> Self {
        Self {
            rule,
            limits: SpotLimits::default(),
            closed: None,
            open: Vec::new(),
        }
    }

    /// A stream with other bounds that also keeps every spot that leaves it (idle, past its span or pushed out by the limit)
    /// for [`SpotStream::take_closed`], with its final number of readings.
    pub fn with_limits(rule: PublishRule, limits: SpotLimits) -> Self {
        Self {
            limits,
            closed: Some(Vec::new()),
            ..Self::new(rule)
        }
    }

    /// The spots that left the stream since the last call, in the order they left (empty for a stream made by
    /// [`SpotStream::new`]).
    pub fn take_closed(&mut self) -> Vec<Spot> {
        self.closed.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Closes every open spot (the end of the input); they can be taken with [`SpotStream::take_closed`].
    pub fn close_all(&mut self) {
        let all = std::mem::take(&mut self.open);
        if let Some(c) = self.closed.as_mut() {
            c.extend(all.iter().map(Open::spot));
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
                    && self
                        .limits
                        .max_span_s
                        .is_none_or(|s| r.t_first - g.t_start <= s)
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
                g.t_start = g.t_start.min(r.t_first);
                g.t_last = g.t_last.max(r.t_last);
                let at = g.readings.partition_point(|x| x.t_first <= r.t_first);
                g.readings.insert(at, r);
                if g.readings.len() > self.limits.max_readings.max(1) {
                    g.readings.remove(0);
                }
                i
            }
            None => {
                if self.open.len() >= self.limits.max_open.max(1) {
                    if let Some(old) = self
                        .open
                        .iter()
                        .enumerate()
                        .min_by(|(ia, a), (ib, b)| a.t_last.total_cmp(&b.t_last).then(ia.cmp(ib)))
                        .map(|(i, _)| i)
                    {
                        let gone = self.open.remove(old);
                        if let Some(c) = self.closed.as_mut() {
                            c.push(gone.spot());
                        }
                    }
                }
                self.open.push(Open {
                    call: r.call.clone(),
                    rf_sum: r.rf_hz,
                    count: 1,
                    t_start: r.t_first,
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
    /// later reading of the callsign starts a new spot), and with [`SpotLimits::max_span_s`] also
    /// those that started more than the span plus [`SPAN_SLACK_S`] ago. Returns how many were closed.
    pub fn tick(&mut self, now_s: f64) -> usize {
        let before = self.open.len();
        let span = self.limits.max_span_s;
        let keep = |g: &Open| {
            now_s - g.t_last <= MERGE_MAX_GAP_S
                && span.is_none_or(|s| now_s - g.t_start <= s + SPAN_SLACK_S)
        };
        if let Some(c) = self.closed.as_mut() {
            c.extend(self.open.iter().filter(|g| !keep(g)).map(Open::spot));
        }
        self.open.retain(keep);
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

#[cfg(test)]
mod limit_tests {
    use super::*;

    fn reading(call: &str, t: f64) -> Reading {
        Reading {
            call: call.into(),
            confidence: 0.9,
            rf_hz: 7_010_000.0,
            t_first: t,
            t_last: t + 2.0,
            snr_db: 15.0,
            wpm: Some(28.0),
            cq: true,
            rtty: false,
            gaps: false,
            file: "live".into(),
            file_id: "40m".into(),
            track: 1,
        }
    }

    #[test]
    fn a_stream_with_limits_hands_back_what_leaves_it_with_the_final_count() {
        let limits = SpotLimits {
            max_open: 2,
            max_readings: 8,
            max_span_s: Some(600.0),
        };
        let mut s = SpotStream::with_limits(PublishRule::default(), limits);
        s.push_reading(reading("SP9AAA", 0.0));
        s.push_reading(reading("SP9AAA", 100.0));
        s.push_reading(reading("SP9BBB", 110.0));
        // the limit: the one idle longest leaves
        s.push_reading(reading("SP9CCC", 120.0));
        let gone = s.take_closed();
        assert_eq!(gone.len(), 1);
        assert_eq!((gone[0].call.as_str(), gone[0].n_reads), ("SP9AAA", 2));
        // the span: a reading past it starts a new spot, and the old one leaves in `tick`
        s.push_reading(reading("SP9CCC", 400.0));
        s.push_reading(reading("SP9CCC", 721.0));
        assert_eq!(s.len(), 2);
        // SP9BBB is idle, the first SP9CCC is past its span
        s.tick(400.0 + 600.0);
        let gone = s.take_closed();
        assert_eq!(
            gone.iter()
                .map(|g| (g.call.as_str(), g.n_reads))
                .collect::<Vec<_>>(),
            [("SP9BBB", 1), ("SP9CCC", 2)]
        );
        s.close_all();
        assert_eq!(s.take_closed().len(), 1);
        assert!(s.is_empty());
    }

    #[test]
    fn a_stream_without_limits_keeps_nothing() {
        let mut s = SpotStream::new(PublishRule::default());
        s.push_reading(reading("SP9AAA", 0.0));
        s.tick(10_000.0);
        assert!(s.take_closed().is_empty());
        s.push_reading(reading("SP9AAA", 0.0));
        s.close_all();
        assert!(s.is_empty() && s.take_closed().is_empty());
        assert_eq!(SpotLimits::default().max_open, MAX_OPEN_SPOTS);
    }
}
