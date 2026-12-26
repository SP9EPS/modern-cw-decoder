//! Where a DX station really listens (FUNC3.2): every answer of the DX station ([`crate::dxwatch::DxWorked`]) is joined with the
//! place in the pile-up where the answered station was just read sending that callsign.
//!
//! **Only the callsign joins the two.** Time or distance alone proved useless (`docs/results/pomysly-odrzucone-2026-12-11.md`), so
//! without exactly one place for the callsign the answer is "unknown", which is a normal result. The module does not know where the
//! readings come from: it takes a callsign, a time and an offset from the DX station's own frequency. Values: `docs/QUESTIONS.md`,
//! „2026-12-23 — FUNC3: progi FUNC3.2 przyjęte, domyślnie 16 torów”.

use crate::dxwatch::{DxView, DxWorked, LISTEN_VALID_S};
use crate::wordfeed::Word;
use crate::words::{classify_masked, WordKind};

/// A reading counts from this long before the callsign in the DX station's answer ...
pub const BEFORE_S: f64 = 30.0;
/// ... to this long after it.
pub const AFTER_S: f64 = 10.0;
/// Readings of one callsign within this range are one place.
pub const SAME_PLACE_HZ: f64 = 100.0;
/// A reading this near to the DX station's frequency is probably the DX station itself.
pub const OWN_TONE_HZ: f64 = 100.0;
/// "n of the last 4": the answers the count is made of.
pub const RECENT: usize = 4;
/// Hits needed for a direction.
pub const TREND_AFTER: usize = 3;
/// The last [`TREND_AFTER`] hits moved at least this far together: a direction.
pub const TREND_MIN_HZ: f64 = 100.0;
/// No single step may go back more than this.
pub const TREND_BACK_HZ: f64 = 50.0;
/// Readings are dropped when they are this old: the DX station may complete a callsign a minute after a fragment.
const KEEP_S: f64 = 120.0;
/// Most readings kept (32 channels of callsigns for [`KEEP_S`] stay far below).
const MAX_READINGS: usize = 2000;

/// A callsign read in the pile-up.
#[derive(Clone, Debug, PartialEq)]
struct Reading {
    call: String,
    t: f64,
    offset_hz: f64,
}

/// An answer of the DX station and where the answered station called.
#[derive(Clone, Debug, PartialEq)]
pub struct DxLink {
    /// The callsign as the DX station sent it (as in [`DxWorked`]).
    pub call: String,
    /// Stream time of the answer.
    pub t: f64,
    /// Frequency of the caller minus that of the DX station, Hz; `None` = unknown.
    pub offset_hz: Option<f64>,
}

/// How the listening place moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trend {
    /// To higher frequencies.
    Up,
    /// To lower frequencies.
    Down,
    /// It stays.
    Steady,
}

/// What the card shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DxListenView {
    /// The answers, oldest first (as many as the DX card lists).
    pub links: Vec<DxLink>,
    /// The offset of the newest answer that has one, while it is not older than [`LISTEN_VALID_S`].
    pub offset_hz: Option<f64>,
    /// Stream time of that answer.
    pub offset_t: Option<f64>,
    /// The offsets of the last [`RECENT`] answers that have one and are not older than [`LISTEN_VALID_S`], newest first: the marks on
    /// the waterfall.
    pub places: Vec<f64>,
    /// `offset_hz` is from before the receiver was tuned to another tone: shown as old, and `places` has none of that time.
    pub moved: bool,
    /// Answers with an offset among the last [`RECENT`] ...
    pub known: usize,
    /// ... of this many.
    pub recent: usize,
    /// Where it moves, from [`TREND_AFTER`] hits on.
    pub trend: Option<Trend>,
}

/// Joins the answers of the DX station with the callsigns read in the pile-up.
#[derive(Clone, Debug, Default)]
pub struct DxListenTracker {
    readings: Vec<Reading>,
    links: Vec<DxLink>,
    dx_call: Option<String>,
    /// The answers up to this time were counted from another tone ([`DxListenTracker::forget_readings`]).
    old_until: Option<f64>,
}

/// Whether the DX station's `sent` may be the callsign `call`: the same, or for a part with `?` its beginning or end.
fn fits(sent: &str, call: &str) -> bool {
    match (sent.strip_suffix('?'), sent.strip_prefix('?')) {
        (Some(part), _) if !part.is_empty() => call.starts_with(part) || call.ends_with(part),
        (_, Some(part)) if !part.is_empty() => call.ends_with(part),
        _ => sent == call,
    }
}

/// The offset of the newest of `of` when all are at one place.
fn one_place(of: &[&Reading]) -> Option<f64> {
    let lo = of.iter().map(|r| r.offset_hz).fold(f64::INFINITY, f64::min);
    let hi = of.iter().map(|r| r.offset_hz).fold(f64::MIN, f64::max);
    (hi - lo <= SAME_PLACE_HZ).then_some(())?;
    of.iter()
        .max_by(|a, b| a.t.total_cmp(&b.t))
        .map(|r| r.offset_hz)
}

fn trend(hits: &[f64]) -> Option<Trend> {
    let last = &hits[hits.len().checked_sub(TREND_AFTER)?..];
    let moved = last.last()? - last.first()?;
    let steps = || last.windows(2).map(|w| w[1] - w[0]);
    let lo = last.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = last.iter().copied().fold(f64::MIN, f64::max);
    if moved >= TREND_MIN_HZ && steps().all(|s| s >= -TREND_BACK_HZ) {
        Some(Trend::Up)
    } else if moved <= -TREND_MIN_HZ && steps().all(|s| s <= TREND_BACK_HZ) {
        Some(Trend::Down)
    } else {
        (hi - lo < TREND_MIN_HZ).then_some(Trend::Steady)
    }
}

/// Whether the station listens on its own frequency, as near as it can be told ([`OWN_TONE_HZ`]).
pub fn is_simplex(offset_hz: f64) -> bool {
    offset_hz.abs() <= OWN_TONE_HZ
}

impl DxListenTracker {
    /// Nothing heard, nothing answered.
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets everything (another DX station, a new session).
    pub fn clear(&mut self) {
        self.readings.clear();
        self.links.clear();
        self.old_until = None;
    }

    /// Forgets the callsigns read so far, not the answers joined already: the receiver was tuned to another tone or a file jumped to
    /// another place, so the old offsets say nothing about the next answers.
    /// Until one of these has a place, the view is [`DxListenView::moved`]: it may be another station that is heard now.
    pub fn forget_readings(&mut self) {
        self.readings.clear();
        self.old_until = self.links.last().map(|l| l.t).or(self.old_until);
    }

    /// The callsign of the DX station as the DX card has it. Another station than before starts from nothing; a callsign that is only
    /// now known, or is taken away, changes nothing.
    pub fn set_dx_call(&mut self, call: Option<&str>) {
        let Some(call) = call
            .map(|c| c.trim().to_uppercase())
            .filter(|c| !c.is_empty())
        else {
            return;
        };
        if self.dx_call.as_ref().is_some_and(|old| *old != call) {
            self.clear();
        }
        self.dx_call = Some(call);
    }

    /// A finished word of a pile-up channel, `offset_hz` above the DX station at that moment. Words that are not a callsign are
    /// ignored.
    pub fn heard(&mut self, w: &Word, offset_hz: f64) {
        if !offset_hz.is_finite() || classify_masked(&w.text, &w.masked) != WordKind::Call {
            return;
        }
        if self.readings.len() >= MAX_READINGS {
            self.readings.remove(0);
        }
        self.readings.push(Reading {
            call: w.text.clone(),
            t: w.t_end,
            offset_hz,
        });
    }

    /// The list of answers as it is now at stream time `now_s`; `split` = the DX station says that it listens elsewhere (`UP`,
    /// `DN`, `QSX`). An answer the DX station corrected is gone from the list and so from the links; the corrected one is joined
    /// anew. An answer is settled [`AFTER_S`] after it: later readings do not change it.
    pub fn update(&mut self, worked: &[DxWorked], split: bool, now_s: f64) {
        let old = std::mem::take(&mut self.links);
        self.links = worked
            .iter()
            .map(|w| {
                let known = old.iter().find(|l| l.call == w.call && l.t == w.t);
                match known {
                    Some(l) if now_s > w.t + AFTER_S + 2.0 => l.clone(),
                    _ => DxLink {
                        call: w.call.clone(),
                        t: w.t,
                        offset_hz: self.place_of(w, split),
                    },
                }
            })
            .collect();
        self.readings.retain(|r| now_s - r.t <= KEEP_S);
    }

    /// [`DxListenTracker::update`] with what the DX card knows at `now_s`.
    pub fn follow(&mut self, card: &DxView, now_s: f64) {
        self.update(&card.worked, card.says_split(), now_s);
    }

    fn place_of(&self, w: &DxWorked, split: bool) -> Option<f64> {
        let of: Vec<&Reading> = self
            .readings
            .iter()
            .filter(|r| r.t >= w.t - BEFORE_S && r.t <= w.t + AFTER_S && fits(&w.call, &r.call))
            .collect();
        let first = of.first()?;
        if of.iter().any(|r| r.call != first.call) {
            return None;
        }
        let (own, away): (Vec<&Reading>, Vec<&Reading>) = of
            .into_iter()
            .partition(|r| r.offset_hz.abs() <= OWN_TONE_HZ);
        if !away.is_empty() {
            return one_place(&away);
        }
        // the word of the answer itself has the time `w.t`
        let before: Vec<&Reading> = own.into_iter().filter(|r| r.t < w.t - 0.1).collect();
        (!split).then(|| one_place(&before))?
    }

    /// The view at stream time `now_s`.
    pub fn view(&self, now_s: f64) -> DxListenView {
        let hits: Vec<(f64, f64)> = self
            .links
            .iter()
            .filter_map(|l| Some((l.t, l.offset_hz?)))
            .filter(|(t, _)| now_s - t <= LISTEN_VALID_S)
            .collect();
        let recent = &self.links[self.links.len().saturating_sub(RECENT)..];
        let old = |t: f64| self.old_until.is_some_and(|until| t <= until);
        DxListenView {
            moved: hits.last().is_some_and(|h| old(h.0)),
            links: self.links.clone(),
            offset_hz: hits.last().map(|h| h.1),
            offset_t: hits.last().map(|h| h.0),
            places: recent
                .iter()
                .rev()
                .filter(|l| now_s - l.t <= LISTEN_VALID_S && !old(l.t))
                .filter_map(|l| l.offset_hz)
                .collect(),
            known: recent.iter().filter(|l| l.offset_hz.is_some()).count(),
            recent: recent.len(),
            trend: trend(&hits.iter().map(|h| h.1).collect::<Vec<_>>()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, t: f64) -> Word {
        Word {
            text: text.into(),
            t_start: t - 1.0,
            t_end: t,
            min_conf: 0.9,
            masked: text.into(),
            prosign: false,
        }
    }

    fn worked(call: &str, t: f64) -> DxWorked {
        DxWorked {
            call: call.into(),
            t,
            t_start: t,
            partial: call.contains('?'),
        }
    }

    /// The offset of one answer at 100 s after the readings `(callsign, time, offset)`.
    fn join(sent: &str, split: bool, heard: &[(&str, f64, f64)]) -> Option<f64> {
        let mut d = DxListenTracker::new();
        for &(c, t, f) in heard {
            d.heard(&word(c, t), f);
        }
        d.update(&[worked(sent, 100.0)], split, 111.0);
        d.view(111.0).offset_hz
    }

    #[test]
    fn the_callsign_joins_the_answer_with_the_caller() {
        let pile = [
            ("SP9XYA", 98.0, 900.0),
            ("SP9XYZ", 98.0, 1400.0),
            ("5NN", 98.5, 700.0),
        ];
        assert_eq!(join("SP9XYZ", true, &pile), Some(1400.0));
        assert_eq!(join("SP9XYA", true, &pile), Some(900.0));
        assert_eq!(join("DL1ABC", true, &pile), None);
        // with the report after the answer
        let late = [("SP9XYZ", 109.0, 1400.0)];
        assert_eq!(join("SP9XYZ", true, &late), Some(1400.0));
        for t in [69.0, 110.5] {
            assert_eq!(join("SP9XYZ", true, &[("SP9XYZ", t, 1400.0)]), None);
        }
    }

    #[test]
    fn two_places_are_unknown_and_near_ones_are_one() {
        let two = [("SP9XYZ", 90.0, 1400.0), ("SP9XYZ", 98.0, 1501.0)];
        assert_eq!(join("SP9XYZ", true, &two), None);
        let one = [("SP9XYZ", 98.0, 1410.0), ("SP9XYZ", 90.0, 1400.0)];
        assert_eq!(join("SP9XYZ", true, &one), Some(1410.0));
    }

    #[test]
    fn a_part_needs_exactly_one_callsign_that_fits() {
        let pile = [("SP9XYZ", 98.0, 1400.0), ("DL1ABC", 98.0, 600.0)];
        for part in ["SP9?", "XYZ?", "?XYZ"] {
            assert_eq!(join(part, true, &pile), Some(1400.0), "{part}");
        }
        assert_eq!(join("OK1?", true, &pile), None);
        let two = [("SP9XYZ", 98.0, 1400.0), ("SP9AB", 98.0, 1400.0)];
        assert_eq!(join("SP9?", true, &two), None);
        assert_eq!(join("?", true, &two), None);
    }

    #[test]
    fn on_its_own_frequency_only_without_up_and_only_before_the_answer() {
        // the word of the answer itself, on the DX station's tone, is no caller
        assert_eq!(join("SP9XYZ", false, &[("SP9XYZ", 100.0, 3.0)]), None);
        let simplex = [("SP9XYZ", 97.0, 20.0), ("SP9XYZ", 100.0, 3.0)];
        assert_eq!(join("SP9XYZ", false, &simplex), Some(20.0));
        assert_eq!(join("SP9XYZ", true, &simplex), None);
        // the DX station's own words never hide the caller
        let split = [("SP9XYZ", 98.0, 1400.0), ("SP9XYZ", 100.0, 3.0)];
        assert_eq!(join("SP9XYZ", true, &split), Some(1400.0));
        assert_eq!(join("SP9XYZ", false, &split), Some(1400.0));
    }

    #[test]
    fn a_corrected_answer_is_joined_anew_and_a_settled_one_stays() {
        let mut d = DxListenTracker::new();
        d.heard(&word("G4XYA", 98.0), 1400.0);
        d.update(&[worked("G4XYZ", 100.0)], true, 101.0);
        assert_eq!(d.view(101.0).links[0].offset_hz, None);
        d.update(&[worked("G4XYA", 105.0)], true, 106.0);
        let v = d.view(106.0);
        assert_eq!((v.links.len(), v.offset_hz), (1, Some(1400.0)));
        // much later the readings are gone, the link is not
        d.update(&[worked("G4XYA", 105.0)], true, 300.0);
        assert!(d.readings.is_empty());
        assert_eq!(d.view(300.0).offset_hz, Some(1400.0));
        // the history stays, the present value ends
        let old = d.view(105.0 + LISTEN_VALID_S + 1.0);
        assert_eq!((old.offset_hz, old.known), (None, 1));
        d.clear();
        assert_eq!(d.view(300.0), DxListenView::default());
    }

    #[test]
    fn the_count_and_the_direction_follow_the_moving_place() {
        let run = |places: &[Option<f64>]| {
            let mut d = DxListenTracker::new();
            let mut list = Vec::new();
            for (i, p) in places.iter().enumerate() {
                let (call, t) = (format!("SP{i}ABC"), 20.0 * (i + 1) as f64);
                if let Some(f) = p {
                    d.heard(&word(&call, t - 2.0), *f);
                }
                list.push(worked(&call, t));
                d.update(&list, true, t + 1.0);
            }
            d.view(20.0 * places.len() as f64 + 1.0)
        };
        let v = run(&[Some(1000.0), Some(1080.0), None, Some(1200.0)]);
        assert_eq!((v.known, v.recent), (3, 4));
        assert_eq!((v.offset_hz, v.trend), (Some(1200.0), Some(Trend::Up)));
        assert_eq!(run(&[Some(1000.0), Some(1200.0)]).trend, None);
        let down = run(&[Some(1500.0), Some(1200.0), Some(1240.0)]);
        assert_eq!(down.trend, Some(Trend::Down));
        let still = run(&[Some(1000.0), Some(1060.0), Some(1010.0)]);
        assert_eq!(still.trend, Some(Trend::Steady));
        let jumps = run(&[Some(1000.0), Some(2000.0), Some(1300.0)]);
        assert_eq!(jumps.trend, None);
    }

    #[test]
    fn another_tone_forgets_the_readings_and_another_station_everything() {
        let mut d = DxListenTracker::new();
        d.set_dx_call(Some("zl7dx"));
        d.heard(&word("SP9XYZ", 98.0), 900.0);
        d.update(&[worked("SP9XYZ", 100.0)], true, 101.0);
        d.heard(&word("DL1ABC", 102.0), 900.0);
        d.forget_readings();
        let list = [worked("SP9XYZ", 100.0), worked("DL1ABC", 115.0)];
        d.update(&list, true, 116.0);
        let v = d.view(116.0);
        assert_eq!(
            (v.links[0].offset_hz, v.links[1].offset_hz),
            (Some(900.0), None)
        );
        assert!(v.moved && v.places.is_empty(), "{v:?}");
        d.heard(&word("SP5AA", 119.0), 700.0);
        let more = [list[0].clone(), list[1].clone(), worked("SP5AA", 120.0)];
        d.update(&more, true, 121.0);
        let v = d.view(121.0);
        assert_eq!((v.moved, v.places.clone()), (false, vec![700.0]));
        d.update(&list, true, 121.0);
        let v = d.view(116.0);
        d.set_dx_call(None);
        d.set_dx_call(Some("ZL7DX"));
        assert_eq!(d.view(116.0), v, "the same station");
        d.set_dx_call(Some("3Y0J"));
        assert_eq!(d.view(116.0), DxListenView::default());
    }

    #[test]
    fn the_places_are_the_last_answers_newest_first_while_they_are_fresh() {
        let mut d = DxListenTracker::new();
        let mut list = Vec::new();
        for (i, call) in ["DL1AA", "DL1BB", "DL1CC", "DL1DD", "DL1EE"]
            .iter()
            .enumerate()
        {
            let t = 100.0 + 20.0 * i as f64;
            if i != 3 {
                d.heard(&word(call, t - 3.0), 1000.0 + 100.0 * i as f64);
            }
            list.push(worked(call, t));
        }
        d.update(&list, true, 181.0);
        let v = d.view(181.0);
        // the last four, one of them unknown; the first answer is no longer among them
        assert_eq!(v.places, [1400.0, 1200.0, 1100.0]);
        assert_eq!((v.offset_hz, v.offset_t), (Some(1400.0), Some(180.0)));
        assert_eq!(
            d.view(120.0 + LISTEN_VALID_S + 1.0).places,
            [1400.0, 1200.0]
        );
        assert!(d.view(1000.0).places.is_empty());
        assert!(is_simplex(-100.0) && !is_simplex(101.0));
    }

    #[test]
    fn the_memory_is_bounded() {
        let mut d = DxListenTracker::new();
        for i in 0..3000 {
            d.heard(&word("SP9XYZ", f64::from(i) * 0.01), 1000.0);
        }
        d.heard(&word("SP9XYZ", 1.0), f64::NAN);
        assert_eq!(d.readings.len(), MAX_READINGS);
    }
}
