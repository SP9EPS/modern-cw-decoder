//! "I am transmitting now" (T40.9): one answer for the whole program, fed by any source that knows the transmit state (the radio's PTT
//! from `rigctld`/`flrig`; and the logger, FUNC2.4). What the receiver decodes while the operator transmits is the operator's own signal
//! (a sidetone or the transmitter heard in the receiver): it must not raise the "my callsign" alarm, make chips or cards, or be labelled
//! as somebody else's text.
//!
//! The gate keeps stretches of stream time. A character is "own" when its time lies in a stretch widened by [`TX_LEAD_S`] before and
//! [`TX_HOLD_S`] after it. Two sources: the operator transmits when any of them says so.

/// A transmit state is seen up to one reading (250 ms) after it began, and the stream time of a reading is that of the latest status
/// event: a stretch starts this much earlier than the reading that showed it (SPEC, "Wyciszenie przy nadawaniu").
pub const TX_LEAD_S: f64 = 0.5;
/// A stretch ends this much after the reading that showed the end: the last element of the own transmission is decoded after the key is up.
pub const TX_HOLD_S: f64 = 0.5;
/// Stretches kept; the oldest goes first.
pub const MAX_STRETCHES: usize = 512;

/// Who reports the transmit state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TxSource {
    /// The PTT of the radio, read through `rigctld` or `flrig`, or the state N1MM reports when it is the source of the radio.
    Radio,
    /// The logger (N1MM `IsTransmitting`, FUNC2.4), when the radio is read another way.
    Logger,
}

/// The stretches of stream time in which the operator transmitted.
#[derive(Clone, Debug, Default)]
pub struct TxGate {
    on: [bool; 2],
    /// (start, end) in stream time; the last one is open (`end` infinite) while the operator transmits.
    stretches: Vec<(f64, f64)>,
}

impl TxGate {
    /// An empty gate: nothing was transmitted.
    pub fn new() -> Self {
        Self::default()
    }

    fn any(&self) -> bool {
        self.on.iter().any(|&b| b)
    }

    /// `source` says at stream time `t` whether the operator transmits. A change of the combined answer opens or closes a stretch;
    /// a repeated answer changes nothing, so the caller may report at every reading.
    pub fn report(&mut self, source: TxSource, t: f64, transmitting: bool) {
        if !t.is_finite() {
            return;
        }
        let was = self.any();
        self.on[source as usize] = transmitting;
        let now = self.any();
        if now && !was {
            let start =
                self.stretches
                    .last()
                    .map_or(t, |&(_, end)| if end.is_finite() { t } else { t.max(0.0) });
            self.stretches.push((start, f64::INFINITY));
            if self.stretches.len() > MAX_STRETCHES {
                self.stretches.remove(0);
            }
        } else if was && !now {
            if let Some(last) = self.stretches.last_mut() {
                if last.1.is_infinite() {
                    last.1 = t.max(last.0);
                }
            }
        }
    }

    /// Whether a source says the operator transmits now.
    pub fn transmitting(&self) -> bool {
        self.any()
    }

    /// Whether a character or a signal at stream time `t` is the operator's own.
    pub fn covers(&self, t: f64) -> bool {
        self.overlaps(t, t)
    }

    /// Whether the stretch `t0..=t1` of stream time touches a transmission of the operator (widened by the lead and the hold).
    pub fn overlaps(&self, t0: f64, t1: f64) -> bool {
        self.stretches
            .iter()
            .rev()
            .any(|&(a, b)| t1 >= a - TX_LEAD_S && t0 <= b + TX_HOLD_S)
    }

    /// The transmissions of the operator inside `t0..=t1`, as reported (without the lead and the hold) and cut to that range, in order;
    /// one that is going on ends at `t1`.
    pub fn stretches_in(&self, t0: f64, t1: f64) -> Vec<(f64, f64)> {
        self.stretches
            .iter()
            .map(|&(a, b)| (a.max(t0), b.min(t1)))
            .filter(|(a, b)| b > a)
            .collect()
    }

    /// Forgets the stretches that ended before `t` (and the hold after them), as the text is pruned.
    pub fn prune_before(&mut self, t: f64) {
        self.stretches.retain(|&(_, b)| b + TX_HOLD_S >= t);
    }

    /// Forgets everything (the text is cleared or a new session starts); the answers of the sources are kept, so a transmission that is
    /// going on continues as a stretch from `t`.
    pub fn reset(&mut self, t: f64) {
        self.stretches.clear();
        if self.any() {
            self.stretches.push((t, f64::INFINITY));
        }
    }

    /// The number of stretches kept (for the tests).
    pub fn len(&self) -> usize {
        self.stretches.len()
    }

    /// No stretch is kept.
    pub fn is_empty(&self) -> bool {
        self.stretches.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_gate_covers_nothing() {
        let g = TxGate::new();
        assert!(!g.covers(0.0) && !g.covers(100.0) && !g.transmitting() && g.is_empty());
    }

    #[test]
    fn a_stretch_is_widened_by_the_lead_and_the_hold() {
        let mut g = TxGate::new();
        g.report(TxSource::Radio, 10.0, true);
        assert!(g.covers(10.0) && g.covers(99.0), "open while it lasts");
        g.report(TxSource::Radio, 14.0, false);
        assert!(!g.covers(9.4), "before the lead");
        assert!(g.covers(9.6) && g.covers(12.0) && g.covers(14.4));
        assert!(!g.covers(14.6), "after the hold");
        assert!(!g.transmitting());
    }

    #[test]
    fn a_repeated_answer_opens_no_second_stretch() {
        let mut g = TxGate::new();
        for t in [1.0, 1.25, 1.5] {
            g.report(TxSource::Radio, t, true);
        }
        g.report(TxSource::Radio, 2.0, false);
        g.report(TxSource::Radio, 2.25, false);
        assert_eq!(g.len(), 1);
    }

    #[test]
    fn the_operator_transmits_when_any_source_says_so() {
        let mut g = TxGate::new();
        g.report(TxSource::Radio, 5.0, true);
        g.report(TxSource::Logger, 5.2, true);
        g.report(TxSource::Radio, 6.0, false);
        assert!(g.transmitting(), "the logger still says yes");
        assert!(g.covers(30.0));
        g.report(TxSource::Logger, 7.0, false);
        assert!(!g.transmitting());
        assert!(g.covers(7.3) && !g.covers(7.6));
        assert_eq!(g.len(), 1);
    }

    #[test]
    fn two_transmissions_leave_the_gap_between_them_free() {
        let mut g = TxGate::new();
        g.report(TxSource::Radio, 0.0, true);
        g.report(TxSource::Radio, 2.0, false);
        g.report(TxSource::Radio, 10.0, true);
        g.report(TxSource::Radio, 12.0, false);
        assert!(g.covers(1.0) && g.covers(11.0));
        assert!(!g.covers(5.0) && !g.covers(8.0));
        assert!(
            g.overlaps(4.0, 9.7),
            "a paragraph that reaches into the second one"
        );
        assert!(!g.overlaps(3.0, 9.0));
    }

    #[test]
    fn the_stretches_of_a_range_are_cut_to_it() {
        let mut g = TxGate::new();
        for (t, on) in [(1.0, true), (3.0, false), (10.0, true)] {
            g.report(TxSource::Radio, t, on);
        }
        assert_eq!(g.stretches_in(2.0, 20.0), [(2.0, 3.0), (10.0, 20.0)]);
        assert!(g.stretches_in(4.0, 9.0).is_empty());
    }

    #[test]
    fn pruning_and_reset_forget_old_stretches() {
        let mut g = TxGate::new();
        g.report(TxSource::Radio, 0.0, true);
        g.report(TxSource::Radio, 2.0, false);
        g.report(TxSource::Radio, 50.0, true);
        g.prune_before(40.0);
        assert_eq!(g.len(), 1);
        g.reset(3.0);
        assert!(g.covers(100.0), "a transmission going on continues");
        g.report(TxSource::Radio, 4.0, false);
        g.reset(5.0);
        assert!(g.is_empty());
    }

    #[test]
    fn a_time_that_is_not_a_number_is_ignored_and_the_list_is_bounded() {
        let mut g = TxGate::new();
        g.report(TxSource::Radio, f64::NAN, true);
        assert!(!g.transmitting() && g.is_empty());
        for i in 0..(MAX_STRETCHES + 10) {
            g.report(TxSource::Radio, i as f64 * 2.0, true);
            g.report(TxSource::Radio, i as f64 * 2.0 + 1.0, false);
        }
        assert_eq!(g.len(), MAX_STRETCHES);
    }
}
