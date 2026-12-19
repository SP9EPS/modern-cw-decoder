//! The read-only checks of the card invariants I1–I8 (T38.20, krok 0a; `testdata/scenarios/INVARIANTS.md`). The scenario runner
//! (`crates/cw-lang/tests/scenarios.rs`) and the card measurement (the data command `card-bench`) read the cards through the same functions.
//! Nothing here changes the card: it only reads the areas, the QSO starts and the swap of each card.

use crate::cty::CtyTable;
use crate::exchtracker::ExchangeView;
use crate::qso::{Area, Areas, CardEngine, QsoBank};
use std::collections::{BTreeMap, BTreeSet};

/// Tolerance of the time comparisons of the invariants (stream seconds).
const EPS_S: f64 = 1e-9;

/// The callsign an area shows, `None` when it is empty or its role is not known (`?`).
fn callsign(a: &Area) -> Option<&str> {
    a.call.as_deref().filter(|c| *c != "?")
}

/// The sender of an exchange as the card names it; `None` when it is not known.
fn sender_of(v: &ExchangeView) -> Option<String> {
    v.sender_text().filter(|s| s != "?")
}

/// The same callsign (the card writes them in capitals; surrounding blanks do not count).
fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// What the invariant checks read of one card at one look: its areas, its QSO starts (a QSO ends at the next start, see
/// [`QsoBank::card_probes`]) and whether the operator's swap is on it. `label` names the card in the text of a violation: `main`
/// or `ch<channel>`.
#[derive(Clone, Debug)]
pub struct CardLook {
    pub label: String,
    pub areas: Areas,
    pub starts: u64,
    pub swapped: bool,
}

/// The cards of one look: the main card and every channel card the bank keeps.
pub type Looks = Vec<CardLook>;

/// The cards as the checks read them now.
pub fn look(card: &QsoBank, checked: Option<&CtyTable>) -> Looks {
    if card.engine() == CardEngine::Automaton {
        return automaton_look(card);
    }
    let probes = card.card_probes();
    let probe = |ch: Option<u32>| probes.iter().find(|p| p.channel == ch).copied();
    let mut out = Vec::new();
    let main = probe(None);
    out.push(CardLook {
        label: "main".to_string(),
        areas: card.areas(checked),
        starts: main.map_or(0, |p| p.qso_starts),
        swapped: main.is_some_and(|p| p.swapped),
    });
    for c in card.channel_cards(checked) {
        let p = probe(Some(c.channel));
        out.push(CardLook {
            label: format!("ch{}", c.channel),
            areas: c.areas,
            starts: p.map_or(0, |p| p.qso_starts),
            swapped: p.is_some_and(|p| p.swapped),
        });
    }
    out
}

/// The cards of one look on the `Automaton` engine (T38.20 B2): the automaton's main card, and its channel cards while the cards per
/// channel are drawn, in channel order. The same shape as [`look`] gives for the old card.
pub fn automaton_look(card: &QsoBank) -> Looks {
    let Some(main) = card.automaton() else {
        return Vec::new();
    };
    let mut out = vec![CardLook {
        label: "main".to_string(),
        areas: main.areas_old(),
        starts: main.qso_id(),
        swapped: main.swap_state_old().swapped,
    }];
    if card.per_channel() {
        for (c, a) in card.automaton_channels() {
            out.push(CardLook {
                label: format!("ch{c}"),
                areas: a.areas_old(),
                starts: a.qso_id(),
                swapped: a.swap_state_old().swapped,
            });
        }
    }
    out
}

/// What the invariant check remembers between two looks at the cards.
pub struct Watch {
    /// I3: the run station of each card, with the QSO starts of that card when it was learned. It holds while that QSO does (the
    /// starts do not change); the next QSO start ends it.
    pub known_run: BTreeMap<String, (String, u64)>,
    /// I5: each card's QSO starts and swap at the previous look.
    pub last: BTreeMap<String, (u64, bool)>,
    /// The stream time of the last forget (a retune, a forgotten station, a new file, a clear); `-inf` before the first one. An
    /// exchange that began before it is what the card showed earlier: it is not learned again (I3) and it must not stay (I4).
    pub since: f64,
    /// I4: the callsigns (upper case) the cards held when they were forgotten.
    pub forgotten: BTreeSet<String>,
    /// I4: the callsigns (upper case) heard since the last forget: a forgotten station that is heard again is not carried over.
    pub spoken: BTreeSet<String>,
    /// The first violation of each invariant in the row, with a text that says where it was.
    pub found: BTreeMap<&'static str, String>,
    /// The (card, invariant) pairs violated at the look being checked (set by [`Watch::fail`]).
    look_now: BTreeSet<(String, &'static str)>,
    /// The pairs violated at the previous look: a pair that stays violated is one violation, not one per look.
    prev_look: BTreeSet<(String, &'static str)>,
    /// How many violations of each invariant began in the checked looks (the onsets of the (card, invariant) pairs). The
    /// row's `found` keeps only the first text; this counts every onset, for the card measurement (the data command `card-bench`).
    pub onsets: BTreeMap<&'static str, u64>,
}

impl Default for Watch {
    fn default() -> Self {
        Watch {
            known_run: BTreeMap::new(),
            last: BTreeMap::new(),
            since: f64::NEG_INFINITY,
            forgotten: BTreeSet::new(),
            spoken: BTreeSet::new(),
            found: BTreeMap::new(),
            look_now: BTreeSet::new(),
            prev_look: BTreeSet::new(),
            onsets: BTreeMap::new(),
        }
    }
}

impl Watch {
    /// Records a violation of `inv`; the first one of the row is kept.
    fn fail(&mut self, inv: &'static str, label: &str, msg: impl FnOnce() -> String) {
        self.look_now.insert((label.to_string(), inv));
        self.found.entry(inv).or_insert_with(msg);
    }

    /// The stations on the cards are forgotten at `now` (a retune, a forgotten station, a new file, a clear): `looks` is the cards as
    /// they were before. The card keeps its exchange until the next report (L8-a3), which is what I4 reports; nothing of the
    /// forgotten stations may carry over to a new exchange.
    pub fn forget(&mut self, looks: &[CardLook], now: f64) {
        self.known_run.clear();
        self.since = now;
        self.spoken.clear();
        self.forgotten.clear();
        for c in looks {
            for a in [&c.areas.run, &c.areas.caller] {
                self.forgotten.extend(callsign(a).map(|s| s.to_uppercase()));
                self.forgotten.extend(
                    a.exchange
                        .as_ref()
                        .and_then(sender_of)
                        .map(|s| s.to_uppercase()),
                );
            }
        }
    }
}

/// The areas of a card in the roles of the truth (T38.20, B0 decision): on a swapped card the card has traded its two areas (see
/// [`QsoBank::areas`]), so the checks read them back, and the station that runs stands in the run area. The areas of a card that is
/// not swapped are read as they are.
fn in_roles(c: &CardLook) -> (&Area, &Area) {
    if c.swapped {
        (&c.areas.caller, &c.areas.run)
    } else {
        (&c.areas.run, &c.areas.caller)
    }
}

/// Checks I1, I2, I3, I7 and I8 on the two areas of one card at stream time `now`. I1, I2, I3 and I7 read the areas in the roles of
/// the truth ([`in_roles`]); I8 is the same for both areas.
fn check_areas(w: &mut Watch, c: &CardLook, now: f64) {
    let label = c.label.as_str();
    let (run_area, caller_area) = in_roles(c);
    let run = callsign(run_area);
    let caller = callsign(caller_area);
    let caller_sender = caller_area.exchange.as_ref().and_then(sender_of);
    // I1: the same station does not stand in both areas
    if let (Some(r), Some(cl)) = (run, caller) {
        if same(r, cl) {
            w.fail("I1", label, || format!("{label}: {r} stands in both areas"));
        }
    }
    // I2: the caller's area does not show the exchange of the run station
    if let (Some(r), Some(s)) = (run, caller_sender.as_deref()) {
        if same(r, s) {
            w.fail("I2", label, || {
                format!("{label}: the caller's area shows the exchange of {r}")
            });
        }
    }
    // I3: a `?` does not replace the run station of the QSO this card has; the QSO ends at its next start (the starts changed)
    let known = match w.known_run.get(label) {
        Some((k, n)) if *n == c.starts => Some(k.clone()),
        _ => None,
    };
    if known.is_none() {
        w.known_run.remove(label);
    }
    if let Some(k) = known {
        if run_area.call.as_deref() == Some("?") {
            w.fail("I3", label, || {
                format!("{label}: `?` in the run area, {k} was the run station")
            });
        }
        if caller_area.call.as_deref() == Some("?")
            && caller_sender.as_deref().is_some_and(|s| same(s, &k))
        {
            w.fail("I3", label, || {
                format!("{label}: `?` stands for {k}, the run station of the QSO")
            });
        }
    }
    // what the run area shows of an exchange from before the last forget is not learned again
    let fresh = w.since == f64::NEG_INFINITY
        || run_area
            .exchange
            .as_ref()
            .map_or(w.since == f64::NEG_INFINITY, |v| v.t_last >= w.since);
    if let (Some(r), true) = (run, fresh) {
        w.known_run
            .insert(label.to_string(), (r.to_string(), c.starts));
    }
    // I7: the report and the field of an area belong to the callsign of that area
    for (name, area) in [("run", run_area), ("caller", caller_area)] {
        if let (Some(cs), Some(s)) = (callsign(area), area.exchange.as_ref().and_then(sender_of)) {
            if !same(cs, &s) {
                w.fail("I7", label, || {
                    format!("{label}: the {name} area shows the exchange of {s} under {cs}")
                });
            }
        }
    }
    // I8: an exchange on the card was heard already (its words start before they end, and not after the look)
    for (name, area) in [("run", run_area), ("caller", caller_area)] {
        if let Some(v) = &area.exchange {
            if v.t_start > v.t_last + EPS_S || v.t_last > now + EPS_S {
                w.fail("I8", label, || {
                    format!(
                        "{label}: the {name} area holds an exchange from {} to {} at {now}",
                        v.t_start, v.t_last
                    )
                });
            }
        }
    }
}

/// I4: after a forget, the cards keep nothing of the forgotten stations. (a) no exchange that began before the forget stays in an
/// area; (b) no station the cards held at the forget is named again, unless it was heard since (`spoken`). Checked on the main card
/// and on every channel card.
fn check_carry_over(w: &mut Watch, looks: &[CardLook]) {
    if w.since == f64::NEG_INFINITY {
        return;
    }
    for c in looks {
        for (name, area) in [("run", &c.areas.run), ("caller", &c.areas.caller)] {
            if let Some(v) = &area.exchange {
                // the exchange of a station heard since the forget is no violation (the definition of 2026-12-04, point 7)
                let heard_since =
                    sender_of(v).is_some_and(|s| w.spoken.contains(&s.to_uppercase()));
                if v.t_start < w.since && !heard_since {
                    w.fail("I4", &c.label, || {
                        format!(
                            "{}: the {name} area keeps the exchange of {} from before the forget",
                            c.label,
                            sender_of(v).unwrap_or_else(|| "?".to_string())
                        )
                    });
                }
            }
            let named = callsign(area)
                .map(str::to_string)
                .into_iter()
                .chain(area.exchange.as_ref().and_then(sender_of));
            for n in named {
                let u = n.to_uppercase();
                if w.forgotten.contains(&u) && !w.spoken.contains(&u) {
                    w.fail("I4", &c.label, || {
                        format!(
                            "{}: the {name} area still names {n}, forgotten at the forget and not heard since",
                            c.label
                        )
                    });
                }
            }
        }
    }
}

/// I5: the operator's swap does not survive the first transmission of the next QSO (SPEC §18, D-5). The card's own rule ends the swap
/// at that start; this check looks at the cards' states: a card whose swap was on at the previous look and whose QSO starts changed
/// by this look (and which is still swapped) is a violation.
fn check_swaps(w: &mut Watch, looks: &[CardLook]) {
    let mut next = BTreeMap::new();
    for c in looks {
        if let Some((n, was)) = w.last.get(&c.label).copied() {
            if was && c.swapped && n != c.starts {
                w.fail("I5", &c.label, || {
                    format!(
                        "{}: the swap of the operator survived the start of the next QSO",
                        c.label
                    )
                });
            }
        }
        next.insert(c.label.clone(), (c.starts, c.swapped));
    }
    w.last = next;
}

/// Checks every invariant on the cards of one look (I1–I5, I7, I8; I6 is in `cw-web`, `cards.rs`).
pub fn check_look(w: &mut Watch, looks: &[CardLook], now: f64) {
    w.look_now.clear();
    for c in looks {
        check_areas(w, c, now);
    }
    check_carry_over(w, looks);
    check_swaps(w, looks);
    // a violation counts once, when it begins: a pair violated at the previous look too is still the same violation
    let now_set = std::mem::take(&mut w.look_now);
    for (_, inv) in now_set.iter().filter(|k| !w.prev_look.contains(*k)) {
        *w.onsets.entry(inv).or_insert(0) += 1;
    }
    w.prev_look = now_set;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(call: &str) -> Area {
        Area {
            call: Some(call.to_string()),
            to: None,
            exchange: None,
        }
    }

    fn card(run: &str, caller: &str) -> Looks {
        vec![CardLook {
            label: "main".to_string(),
            areas: Areas {
                run: area(run),
                caller: area(caller),
            },
            starts: 1,
            swapped: false,
        }]
    }

    #[test]
    fn a_violation_counts_once_while_it_lasts() {
        // I1: the same station in both areas, at three looks; the second look is the same violation
        let mut w = Watch::default();
        check_look(&mut w, &card("DL1ABC", "DL1ABC"), 1.0);
        check_look(&mut w, &card("DL1ABC", "DL1ABC"), 2.0);
        assert_eq!(w.onsets.get("I1"), Some(&1));
        // a clean look ends it; the next violation begins again
        check_look(&mut w, &card("DL1ABC", "SP9XYZ"), 3.0);
        check_look(&mut w, &card("DL1ABC", "DL1ABC"), 4.0);
        assert_eq!(w.onsets.get("I1"), Some(&2));
        assert!(w.found.contains_key("I1"));
    }

    /// A card as the cards show it after the operator's X: the areas as they are shown (already traded by the card), the swap on.
    fn swapped_card(run_shown: &str, caller_shown: &str) -> Looks {
        let mut c = card(run_shown, caller_shown);
        c[0].swapped = true;
        c
    }

    #[test]
    fn a_swapped_card_is_read_in_the_roles_of_the_truth() {
        // DL1ABC runs and is learned on the card as it is; then the operator presses X: the card shows its run area with the old
        // caller area (`?`) and DL1ABC in the caller area. In the roles of the truth DL1ABC runs: no I3, no other violation.
        let mut w = Watch::default();
        check_look(&mut w, &card("DL1ABC", "SP9XYZ"), 1.0);
        check_look(&mut w, &swapped_card("?", "DL1ABC"), 2.0);
        assert!(
            w.onsets.is_empty(),
            "a swapped card gives no I3: {:?}",
            w.found
        );
        // the card keeps the roles: the station that runs stays in the run area, the caller in the caller area
        check_look(&mut w, &swapped_card("SP9XYZ", "DL1ABC"), 3.0);
        assert!(w.onsets.is_empty(), "{:?}", w.found);
    }

    #[test]
    fn a_real_i3_is_still_found_in_the_roles_of_the_truth() {
        // not swapped: the run area shows `?` where DL1ABC was the run station
        let mut w = Watch::default();
        check_look(&mut w, &card("DL1ABC", "SP9XYZ"), 1.0);
        check_look(&mut w, &card("?", "SP9XYZ"), 2.0);
        assert_eq!(w.onsets.get("I3"), Some(&1));
        // swapped: the run station's area in the roles of the truth is the displayed caller area; it shows `?`
        let mut w = Watch::default();
        check_look(&mut w, &card("DL1ABC", "SP9XYZ"), 1.0);
        check_look(&mut w, &swapped_card("SP9XYZ", "?"), 2.0);
        assert_eq!(w.onsets.get("I3"), Some(&1), "{:?}", w.found);
        // the same station in both areas is I1 on a swapped card too
        let mut w = Watch::default();
        check_look(&mut w, &swapped_card("DL1ABC", "DL1ABC"), 1.0);
        assert_eq!(w.onsets.get("I1"), Some(&1));
    }

    #[test]
    fn a_clean_card_counts_nothing() {
        let mut w = Watch::default();
        check_look(&mut w, &card("DL1ABC", "SP9XYZ"), 1.0);
        check_look(&mut w, &card("DL1ABC", "SP9XYZ"), 2.0);
        assert!(w.onsets.is_empty());
        assert!(w.found.is_empty());
    }
}
