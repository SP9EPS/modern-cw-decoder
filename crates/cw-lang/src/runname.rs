//! The callsigns with which the station that calls CQ was read (T67.48, SPEC §18 "Znak stacji CQ nie ustępuje jednemu odczytowi"). The card takes the newest one,
//! so one wrong reading would take the place of a callsign that the same station has sent five times. Here one that was read alike in two transmissions stays
//! until another one is as certain. Only what a card shows asks for it: who sent what is told by the newest reading, as before.

use crate::sender::CQ_CALL_MEMORY_S;

/// So many callsigns are kept, those read last.
const NAMES_KEPT: usize = 16;

/// A callsign of the station.
#[derive(Clone, Debug, PartialEq)]
struct Name {
    call: String,
    /// Its last reading ended then, seconds.
    t_s: f64,
    /// So many transmissions had it, and no certain one beside it.
    times: u32,
    /// The certain callsign that stood in the same transmission: this one is a slip in it, until two other transmissions have it.
    slip_of: Option<String>,
}

impl Name {
    /// Two transmissions had it.
    fn is_certain(&self) -> bool {
        self.times >= 2
    }
}

/// The callsigns that stood where only the station that calls CQ gives its own.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RunNames(Vec<Name>);

impl RunNames {
    /// The station was read as `call`, which ended at `t_s`, in the transmission that began at `from_s`. `cq_s`: the last `CQ` in it, or its start: what stood
    /// before that may be of another station, which ended a moment ago.
    pub(crate) fn read(&mut self, call: &str, (from_s, cq_s): (f64, f64), t_s: f64) {
        self.0.retain(|n| t_s - n.t_s <= CQ_CALL_MEMORY_S);
        let before = self.0.iter().position(|n| n.call == call);
        let mut name = match before.map(|i| self.0.remove(i)) {
            Some(n) => n,
            None => Name {
                call: call.to_string(),
                t_s,
                times: 0,
                slip_of: None,
            },
        };
        let beside = self.0.iter().find(|n| n.is_certain() && n.t_s > cq_s);
        match beside.filter(|_| !name.is_certain()) {
            Some(n) => name.slip_of = Some(n.call.clone()),
            None if name.times == 0 || from_s > name.t_s => {
                name.times = name.times.saturating_add(1)
            }
            None => {}
        }
        name.t_s = t_s;
        if name.is_certain() {
            name.slip_of = None;
            let beside = self.0.iter_mut().filter(|n| n.t_s > cq_s);
            for n in beside.filter(|n| !n.is_certain()) {
                n.slip_of = Some(call.to_string());
                n.times = 0;
            }
        }
        if self.0.len() >= NAMES_KEPT {
            self.0.remove(0);
        }
        self.0.push(name);
    }

    /// Whether the station was read as `call` lately.
    pub(crate) fn has(&self, call: &str) -> bool {
        self.0.iter().any(|n| n.call == call)
    }

    /// Nothing is known of the station any more.
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    /// The certain callsign of the station whose newest reading is `now`: the newest one, if it is `now` itself, is `alike`, or stood beside it in one
    /// transmission; else it was another station. `None`: there is none, or `now` is `known`, that one is not and did not stand beside it.
    pub(crate) fn certain(
        &self,
        now: &str,
        now_s: f64,
        alike: impl Fn(&str, &str) -> bool,
        known: impl Fn(&str) -> bool,
    ) -> Option<&str> {
        let at = self.0.iter().rposition(Name::is_certain)?;
        let (best, later) = (&self.0[at], &self.0[at + 1..]);
        let is_slip = |n: &Name| n.slip_of.as_ref() == Some(&best.call);
        let is_slip_of_it = self.0.iter().any(|n| n.call == now && is_slip(n));
        // a quite different callsign since then, not beside this one, was another station
        let other = later
            .iter()
            .any(|n| !is_slip(n) && !alike(&n.call, &best.call));
        let its = best.call == now || is_slip_of_it || alike(now, &best.call) && !other;
        if !its || now_s - best.t_s > CQ_CALL_MEMORY_S {
            return None;
        }
        let settled = best.call == now || is_slip_of_it || !known(now) || known(&best.call);
        settled.then_some(best.call.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(read: &[(&str, f64, f64)]) -> RunNames {
        let mut names = RunNames::default();
        for (call, from_s, t_s) in read {
            names.read(call, (*from_s, *from_s), *t_s);
        }
        names
    }

    /// One letter is another one.
    fn alike(a: &str, b: &str) -> bool {
        a.len() == b.len() && a.bytes().zip(b.bytes()).filter(|(a, b)| a != b).count() == 1
    }

    fn certain<'a>(n: &'a RunNames, now: &str, known: &[&str]) -> Option<&'a str> {
        n.certain(now, 60.0, alike, |c| known.contains(&c))
    }

    #[test]
    fn a_callsign_of_two_transmissions_stays_until_another_one_has_two() {
        let mut n = names(&[("DL1ABC", 1.0, 4.0), ("DL1ABC", 1.0, 6.0)]);
        assert_eq!(certain(&n, "DL1ABC", &[]), None, "one transmission");
        n.read("DL1ABC", (20.0, 20.0), 24.0);
        n.read("DL1ABK", (40.0, 40.0), 44.0);
        assert_eq!(certain(&n, "DL1ABK", &[]), Some("DL1ABC"));
        n.read("DL1ABK", (50.0, 50.0), 54.0);
        assert_eq!(certain(&n, "DL1ABK", &[]), Some("DL1ABK"));
        // and the one before comes back with its next reading
        n.read("DL1ABC", (56.0, 56.0), 58.0);
        assert_eq!(certain(&n, "DL1ABC", &[]), Some("DL1ABC"));
    }

    #[test]
    fn a_callsign_of_the_book_comes_at_once_in_the_place_of_one_that_nobody_knows() {
        let n = names(&[
            ("DL1ABC", 1.0, 4.0),
            ("DL1ABC", 20.0, 24.0),
            ("DL1ABK", 40.0, 44.0),
        ]);
        assert_eq!(certain(&n, "DL1ABK", &["DL1ABK"]), None);
        assert_eq!(certain(&n, "DL1ABK", &["DL1ABK", "DL1ABC"]), Some("DL1ABC"));
    }

    #[test]
    fn another_callsign_is_another_station_unless_both_stood_in_one_transmission() {
        let mut n = names(&[
            ("W6EV", 1.0, 4.0),
            ("W6EV", 20.0, 24.0),
            ("W8K", 40.0, 44.0),
        ]);
        assert_eq!(certain(&n, "W8K", &[]), None);
        // the one before another station says nothing of the one after it, however often that other one was read
        let mut other = n.clone();
        other.read("W6EA", (46.0, 46.0), 48.0);
        assert_eq!(certain(&other, "W6EA", &[]), None);
        other.read("W8K", (50.0, 50.0), 54.0);
        other.read("W6EA", (56.0, 56.0), 58.0);
        other.read("W6ET", (59.0, 59.0), 59.5);
        assert_eq!(certain(&other, "W6ET", &[]), Some("W6EA"));
        other.read("K1XX", (59.6, 59.6), 59.8);
        assert_eq!(certain(&other, "W6ET", &[]), None);
        n.read("W6EV", (40.0, 40.0), 46.0);
        assert_eq!(certain(&n, "W8K", &[]), Some("W6EV"));
        // whoever knows it, and also when the next transmission has only the certain one
        assert_eq!(certain(&n, "W8K", &["W8K"]), Some("W6EV"));
        n.read("W6EV", (50.0, 50.0), 54.0);
        assert_eq!(certain(&n, "W8K", &[]), Some("W6EV"));
        // beside the certain one it never counts, in front of it or after it
        n.read("W8K", (50.0, 50.0), 55.0);
        n.read("W8K", (60.0, 60.0), 64.0);
        assert_eq!(certain(&n, "W8K", &[]), Some("W6EV"));
        n.read("W8K", (70.0, 70.0), 74.0);
        assert_eq!(certain(&n, "W8K", &[]), Some("W8K"));
    }

    #[test]
    fn a_callsign_after_a_new_cq_is_not_beside_the_one_before_it() {
        let mut n = names(&[("W6EV", 1.0, 4.0), ("W6EV", 20.0, 24.0)]);
        n.read("W8K", (20.0, 25.0), 28.0);
        assert_eq!(certain(&n, "W8K", &[]), None);
        n.read("W8K", (30.0, 30.0), 34.0);
        assert_eq!(certain(&n, "W8K", &[]), Some("W8K"));
    }

    #[test]
    fn what_was_read_long_ago_or_before_the_station_was_forgotten_says_nothing() {
        let mut n = names(&[
            ("DL1ABC", 1.0, 4.0),
            ("DL1ABC", 20.0, 24.0),
            ("DL1ABK", 140.0, 144.0),
        ]);
        let late = |n: &RunNames| {
            n.certain("DL1ABK", 145.0, alike, |_| false)
                .map(String::from)
        };
        assert_eq!(late(&n), None);
        assert!(n.has("DL1ABC"));
        n.read("DL1ABK", (146.0, 146.0), 148.0);
        assert!(!n.has("DL1ABC"), "it is not kept either");
        n.clear();
        assert!(!n.has("DL1ABK"));
        for i in 0..40 {
            n.read(&format!("DL1A{i}"), (150.0, 150.0), 151.0);
        }
        assert_eq!(n.0.len(), NAMES_KEPT);
    }
}
