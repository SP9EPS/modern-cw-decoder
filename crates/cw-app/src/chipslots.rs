//! The callsign chips keep their places (T38.17; the same rules as `web/chipslots.js`).
//!
//! A chip takes a place when it first appears and keeps it: new chips come at the end, and a change of its count,
//! confidence or text changes only how it looks. While the pointer is over the list (and [`FREEZE_HOLD_S`] after it
//! leaves) nothing in the list changes: what arrives waits for the thaw. A chip goes when it has been silent for
//! [`remove_after_s`] seconds of stream time; a full list gives its least recently heard chip up for a newer one.
//! Nothing is removed while the list is frozen. The pure parts are here, without a window, so they can be tested.

use crate::callpanel::{chip_order, SortMode, FADE_START_S};
use cw_engine::CallCandidate;

/// How long (seconds of wall time) the list stays frozen after the pointer leaves it.
pub const FREEZE_HOLD_S: f64 = 1.5;
/// A pointer that rests on the list holds it this long after its last movement: one that was put down there does not
/// keep new callsigns away.
pub const FREEZE_REST_S: f64 = 3.0;

/// The silence (stream seconds) after which a chip goes: the time it takes to fade out, at least [`FADE_START_S`].
pub fn remove_after_s(fade_end_s: f64) -> f64 {
    fade_end_s.max(FADE_START_S)
}

/// Whether a slot and a newer candidate are the same station: the same `id`, or the same complete text (a reading of an
/// earlier session has another `id`, RU5-16).
fn same_chip(slot: &CallCandidate, c: &CallCandidate) -> bool {
    slot.id == c.id || (!c.text.contains('?') && slot.text == c.text)
}

/// The chips in their places, in the order they were first shown (changed by [`ChipSlots::update`] and, once, by
/// [`ChipSlots::reorder`]).
#[derive(Clone, Debug, Default)]
pub struct ChipSlots {
    slots: Vec<CallCandidate>,
    /// The ages by the clock, by which a silent chip goes.
    pub ages: cw_engine::utc::Ages,
}

impl ChipSlots {
    /// The chips in their places.
    pub fn slots(&self) -> &[CallCandidate] {
        &self.slots
    }

    /// Brings the places up to date with `incoming` (the session's candidates, newest first) at stream time `now_s`.
    /// A candidate that matches a slot takes its data and keeps the place; a new one goes to the end; a slot silent for
    /// `remove_after` seconds goes; with `capacity` chips shown already, the least recently heard one gives way to a
    /// newer candidate. Empty `incoming` empties the list at once.
    pub fn update(
        &mut self,
        incoming: &[CallCandidate],
        now_s: f64,
        remove_after: f64,
        capacity: usize,
    ) {
        if incoming.is_empty() {
            self.slots.clear();
            return;
        }
        let ages = &self.ages;
        let idle = |c: &CallCandidate| ages.of(c.t_last, now_s) >= remove_after;
        self.slots.retain(|s| !idle(s));
        let cap = capacity.max(1);
        for c in incoming {
            // a silent candidate is not brought back: it would come and go
            if idle(c) {
                continue;
            }
            if let Some(i) = self.slots.iter().position(|s| same_chip(s, c)) {
                self.slots[i] = c.clone();
                continue;
            }
            if self.slots.len() >= cap {
                let oldest = self
                    .slots
                    .iter()
                    .enumerate()
                    .min_by(|a, b| a.1.t_last.total_cmp(&b.1.t_last))
                    .map(|(i, s)| (i, s.t_last));
                match oldest {
                    // the new one is older than everything shown
                    Some((_, t)) if t >= c.t_last => continue,
                    Some((i, _)) => {
                        self.slots.remove(i);
                    }
                    None => {}
                }
            }
            self.slots.push(c.clone());
        }
        // a smaller capacity than the chips shown (the setting went down): the least recently heard ones give way (T38.17)
        while self.slots.len() > cap {
            let oldest = self
                .slots
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.t_last.total_cmp(&b.1.t_last))
                .map(|(i, _)| i);
            match oldest {
                Some(i) => {
                    self.slots.remove(i);
                }
                None => break,
            }
        }
    }

    /// The user picked an order (a click on the sort button): the places are set once, in that order.
    pub fn reorder(&mut self, mode: SortMode) {
        self.slots.sort_by(|a, b| chip_order(mode, a, b));
    }
}

/// A freeze that follows the pointer: frozen while it is over the list and for [`FREEZE_HOLD_S`] after it leaves.
#[derive(Clone, Copy, Debug, Default)]
pub struct FreezeHold {
    until_s: Option<f64>,
}

impl FreezeHold {
    /// Whether a pointer on the list, last moved `still_s` seconds ago, counts as being over it: [`FreezeHold::frozen`] adds [`FREEZE_HOLD_S`], so the
    /// list is held for [`FREEZE_REST_S`]. A button that is `down` holds it as long as it is down.
    pub fn held_by(still_s: f64, down: bool) -> bool {
        down || still_s < FREEZE_REST_S - FREEZE_HOLD_S
    }

    /// Whether the list is frozen at wall time `now_s`, given whether the pointer is over it now.
    pub fn frozen(&mut self, over: bool, now_s: f64) -> bool {
        if over {
            self.until_s = Some(now_s + FREEZE_HOLD_S);
        }
        self.until_s.is_some_and(|t| now_s < t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_engine::CallStatus;

    fn chip(id: u32, text: &str, seen: u32, t_last: f64) -> CallCandidate {
        CallCandidate {
            id,
            text: text.into(),
            min_conf: 0.9,
            mean_conf: 0.9,
            seen,
            agree: seen,
            pos_conf: Vec::new(),
            t_first: 0.0,
            t_last,
            status: CallStatus::Exact,
            matches: Vec::new(),
            alts: Vec::new(),
            freq_min_hz: 600.0,
            freq_max_hz: 600.0,
            channel: 0,
        }
    }

    fn texts(s: &ChipSlots) -> Vec<String> {
        s.slots().iter().map(|c| c.text.clone()).collect()
    }

    #[test]
    fn new_chips_come_at_the_end_and_keep_their_places() {
        let mut s = ChipSlots::default();
        // the source is newest first
        s.update(&[chip(1, "AAA1A", 1, 10.0)], 10.0, 300.0, 12);
        s.update(
            &[chip(2, "BBB2B", 1, 20.0), chip(1, "AAA1A", 1, 10.0)],
            20.0,
            300.0,
            12,
        );
        assert_eq!(texts(&s), ["AAA1A", "BBB2B"]);
        // a newer station and a changed count of the first one: the order does not change, only the chip's data
        s.update(
            &[
                chip(3, "CCC3C", 1, 30.0),
                chip(2, "BBB2B", 1, 20.0),
                chip(1, "AAA1A", 4, 30.0),
            ],
            30.0,
            300.0,
            12,
        );
        assert_eq!(texts(&s), ["AAA1A", "BBB2B", "CCC3C"]);
        assert_eq!(s.slots()[0].seen, 4);
    }

    #[test]
    fn a_partial_reading_that_completes_keeps_its_place() {
        let mut s = ChipSlots::default();
        s.update(
            &[chip(1, "AAA1A", 1, 10.0), chip(2, "DL?ABC", 1, 11.0)],
            11.0,
            300.0,
            12,
        );
        // the partial one of id 2 becomes complete (same id) and jumps to the top of the newest-first source
        s.update(
            &[chip(2, "DL1ABC", 2, 20.0), chip(1, "AAA1A", 1, 10.0)],
            20.0,
            300.0,
            12,
        );
        assert_eq!(texts(&s), ["AAA1A", "DL1ABC"]);
    }

    #[test]
    fn a_reading_of_an_earlier_session_with_the_same_text_is_the_same_chip() {
        let mut s = ChipSlots::default();
        s.update(
            &[chip(1, "AAA1A", 1, 10.0), chip(2, "BBB2B", 1, 11.0)],
            11.0,
            300.0,
            12,
        );
        s.update(
            &[chip(9, "AAA1A", 2, 12.0), chip(2, "BBB2B", 1, 11.0)],
            12.0,
            300.0,
            12,
        );
        assert_eq!(texts(&s), ["AAA1A", "BBB2B"]);
    }

    #[test]
    fn a_chip_goes_after_its_silence_and_not_before() {
        let mut s = ChipSlots::default();
        s.update(
            &[chip(1, "AAA1A", 1, 10.0), chip(2, "BBB2B", 1, 100.0)],
            100.0,
            300.0,
            12,
        );
        // silent for 299 s: still in its place, although the source has dropped it
        s.update(&[chip(2, "BBB2B", 1, 100.0)], 309.0, 300.0, 12);
        assert_eq!(texts(&s), ["AAA1A", "BBB2B"]);
        // silent for 301 s: gone, and the source still listing it does not bring it back
        s.update(
            &[chip(1, "AAA1A", 1, 10.0), chip(2, "BBB2B", 1, 100.0)],
            311.0,
            300.0,
            12,
        );
        assert_eq!(texts(&s), ["BBB2B"]);
    }

    #[test]
    fn a_full_list_gives_way_to_a_newer_chip_only_by_the_least_recent_one() {
        let mut s = ChipSlots::default();
        s.update(
            &[chip(1, "AAA1A", 1, 10.0), chip(2, "BBB2B", 1, 20.0)],
            20.0,
            300.0,
            2,
        );
        s.update(
            &[chip(3, "CCC3C", 1, 30.0), chip(2, "BBB2B", 1, 20.0)],
            30.0,
            300.0,
            2,
        );
        assert_eq!(texts(&s), ["BBB2B", "CCC3C"]);
        // an older candidate than everything shown does not take a place
        s.update(
            &[chip(4, "DDD4D", 1, 5.0), chip(2, "BBB2B", 1, 20.0)],
            30.0,
            300.0,
            2,
        );
        assert_eq!(texts(&s), ["BBB2B", "CCC3C"]);
    }

    #[test]
    fn a_smaller_capacity_trims_the_list_to_it_by_the_least_recent_chips() {
        // the chip count setting went down from 3 to 2: the least recently heard chip gives way, the others keep their places
        let mut s = ChipSlots::default();
        let all = [
            chip(3, "CCC3C", 1, 30.0),
            chip(2, "BBB2B", 1, 20.0),
            chip(1, "AAA1A", 1, 10.0),
        ];
        s.update(&all, 30.0, 300.0, 12);
        assert_eq!(texts(&s), ["CCC3C", "BBB2B", "AAA1A"]);
        s.update(&all, 30.0, 300.0, 2);
        assert_eq!(texts(&s), ["CCC3C", "BBB2B"]);
    }

    #[test]
    fn empty_source_empties_the_list() {
        let mut s = ChipSlots::default();
        s.update(&[chip(1, "AAA1A", 1, 10.0)], 10.0, 300.0, 12);
        s.update(&[], 11.0, 300.0, 12);
        assert!(s.slots().is_empty());
    }

    #[test]
    fn reorder_sets_the_places_once() {
        let mut s = ChipSlots::default();
        s.update(
            &[
                chip(3, "CCC3C", 3, 80.0),
                chip(2, "BBB2B", 3, 50.0),
                chip(1, "AAA1A", 1, 100.0),
            ],
            100.0,
            300.0,
            12,
        );
        s.reorder(SortMode::Surest);
        assert_eq!(texts(&s), ["CCC3C", "BBB2B", "AAA1A"]);
        // a later update keeps that order
        s.update(
            &[chip(4, "DDD4D", 1, 110.0), chip(1, "AAA1A", 1, 100.0)],
            110.0,
            300.0,
            12,
        );
        assert_eq!(texts(&s), ["CCC3C", "BBB2B", "AAA1A", "DDD4D"]);
    }

    #[test]
    fn the_freeze_holds_for_the_hold_after_the_pointer_leaves() {
        let mut f = FreezeHold::default();
        assert!(!f.frozen(false, 0.0));
        assert!(f.frozen(true, 1.0));
        assert!(f.frozen(false, 2.0), "still frozen 1 s after leaving");
        assert!(
            !f.frozen(false, 1.0 + FREEZE_HOLD_S + 0.01),
            "thawed after the hold"
        );
    }

    #[test]
    fn changes_during_the_freeze_wait_for_the_thaw() {
        // what the panel does per frame: the places are updated only when the list is not frozen
        let mut s = ChipSlots::default();
        let mut f = FreezeHold::default();
        s.update(&[chip(1, "AAA1A", 1, 10.0)], 10.0, 300.0, 12);
        let frozen = f.frozen(true, 1.0);
        assert!(frozen);
        if !frozen {
            s.update(
                &[chip(2, "BBB2B", 1, 11.0), chip(1, "AAA1A", 1, 10.0)],
                11.0,
                300.0,
                12,
            );
        }
        assert_eq!(texts(&s), ["AAA1A"], "the newcomer waits");
        let frozen = f.frozen(false, 1.5);
        assert!(frozen, "the hold is on");
        let frozen = f.frozen(false, 1.0 + FREEZE_HOLD_S + 0.1);
        assert!(!frozen);
        s.update(
            &[chip(2, "BBB2B", 1, 11.0), chip(1, "AAA1A", 1, 10.0)],
            11.0,
            300.0,
            12,
        );
        assert_eq!(texts(&s), ["AAA1A", "BBB2B"], "applied after the thaw");
    }

    #[test]
    fn remove_after_is_the_fade_time_but_not_below_the_fade_start() {
        assert_eq!(remove_after_s(300.0), 300.0);
        assert_eq!(remove_after_s(600.0), 600.0);
        assert_eq!(remove_after_s(10.0), FADE_START_S);
    }
}
