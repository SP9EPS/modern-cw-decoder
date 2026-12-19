//! Natural repeats in the Learn area (M49, T49.14): a station that sends the same over again and again (a CQ loop, a beacon, a callsign
//! three times) is noticed, the learner is told "this is the 4th time", and the text of such a repeat stays hidden until "Show all".
//!
//! Two overs are the same when their decoded texts are alike enough ([`similarity`], the share of characters that agree after the edit
//! distance, spaces and `?` left out); the decoder reads the same sending a little differently every time, so equality is no test. The
//! thresholds were written before the code (`docs/QUESTIONS.md`, entry "T49.14 do T49.16") from the baseline of
//! `docs/results/m49-e5-pomiary-bazowe.md`: the same sending read at 0.81 to 1.00, different overs at most 0.52.

use crate::reveal::LearnSnapshot;
use std::collections::BTreeMap;

/// A finished over is a repeat of the one before it when its text is at least this alike (and both have [`MIN_FULL_CHARS`]).
pub const REPEAT_FULL: f64 = 0.70;
/// The overs have at least this many characters (spaces and `?` not counted) before a finished over can be a repeat.
pub const MIN_FULL_CHARS: usize = 6;
/// An over that is still being sent is a repeat when it has this many characters and its beginning is at least [`REPEAT_PREFIX_SHORT`] alike.
pub const PREFIX_SHORT: usize = 12;
/// The likeness the beginning of an over of [`PREFIX_SHORT`] characters needs.
pub const REPEAT_PREFIX_SHORT: f64 = 0.80;
/// An over that is still being sent is a repeat at this many characters when its beginning is at least [`REPEAT_FULL`] alike.
pub const PREFIX_LONG: usize = 20;
/// The overs kept per channel (the chain of repeats runs through them).
pub const KEEP_OVERS: usize = 12;
/// The channels kept.
pub const MAX_CHANNELS: usize = 8;

/// The text of an over as it is compared: upper case, without spaces and without the `?` the decoder puts for a letter it could not read.
pub fn normalize(items: impl Iterator<Item = String>) -> Vec<char> {
    let mut out = Vec::new();
    for t in items {
        for c in t.chars() {
            if c != ' ' && c != '?' {
                out.extend(c.to_uppercase());
            }
        }
    }
    out
}

/// The edit distance (insert, delete, replace, each 1) of two texts.
fn edit_distance(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            let del = prev[j + 1] + 1;
            let ins = cur[j] + 1;
            cur.push(sub.min(del).min(ins));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// How alike two normalised texts are, 0 to 1: `1 - distance / length of the longer`. Two empty texts are not alike (0).
pub fn similarity(a: &[char], b: &[char]) -> f64 {
    let n = a.len().max(b.len());
    if n == 0 {
        return 0.0;
    }
    1.0 - edit_distance(a, b) as f64 / n as f64
}

/// Whether `cur` repeats `prev`. A finished over (`closed`) is compared as a whole; an over still being sent is compared by its beginning against
/// the same number of characters of `prev` (`PREFIX_SHORT` characters at [`REPEAT_PREFIX_SHORT`], `PREFIX_LONG` at [`REPEAT_FULL`]); an over that
/// has grown longer than `prev` is compared as a whole too.
pub fn decide(prev: &[char], cur: &[char], closed: bool) -> bool {
    if prev.len() < MIN_FULL_CHARS || cur.len() < MIN_FULL_CHARS {
        return false;
    }
    if closed || cur.len() >= prev.len() {
        return similarity(prev, cur) >= REPEAT_FULL;
    }
    let n = cur.len();
    if n < PREFIX_SHORT {
        return false;
    }
    let sim = similarity(&prev[..n], cur);
    sim >= REPEAT_PREFIX_SHORT || (n >= PREFIX_LONG && sim >= REPEAT_FULL)
}

#[derive(Clone, Debug)]
struct Over {
    t_start: f64,
    text: Vec<char>,
    count: u32,
    closed: bool,
}

/// What the screen needs to know about one row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowNote {
    /// This is the `n`-th time the station sends the same over (`Some(n)` with `n >= 2`).
    pub repeat: Option<u32>,
    /// The text of the row is hidden until "Show all" ([`RepeatTracker::release`]).
    pub held: bool,
}

/// The chain of overs of each channel and the repeats in it. Feed it the live snapshot of the channel ([`RepeatTracker::observe_live`]), then
/// apply it to the snapshot that is drawn ([`RepeatTracker::apply`]: that one may be a replay).
#[derive(Clone, Debug, Default)]
pub struct RepeatTracker {
    chans: BTreeMap<u32, Vec<Over>>,
    /// Rows that began at or before this stream time are not held any more (the learner pressed "Show all"); per channel.
    released: BTreeMap<u32, f64>,
}

impl RepeatTracker {
    /// An empty tracker.
    pub fn new() -> Self {
        RepeatTracker::default()
    }

    /// Forgets everything (a new session, the text was cleared).
    pub fn clear(&mut self) {
        self.chans.clear();
        self.released.clear();
    }

    /// Takes the overs of the live snapshot of a channel (at most the newest three rows): a new row is added to the chain, a known one gets its
    /// text so far, and the counts of the chain are made again. The rows before the last one are finished.
    pub fn observe_live(&mut self, snap: &LearnSnapshot) {
        if snap.rows.is_empty() {
            return;
        }
        if !self.chans.contains_key(&snap.channel) && self.chans.len() >= MAX_CHANNELS {
            return;
        }
        let chain = self.chans.entry(snap.channel).or_default();
        let last = snap.rows.len() - 1;
        for (i, row) in snap.rows.iter().enumerate() {
            let text = normalize(row.raw.iter().map(|it| it.text.clone()));
            if let Some(o) = chain.iter_mut().find(|o| o.t_start == row.t_start) {
                o.text = text;
                o.closed = i < last;
            } else if chain.last().is_none_or(|o| o.t_start < row.t_start) {
                chain.push(Over {
                    t_start: row.t_start,
                    text,
                    count: 1,
                    closed: i < last,
                });
            }
        }
        while chain.len() > KEEP_OVERS {
            chain.remove(0);
        }
        for i in 0..chain.len() {
            let prev = if i == 0 {
                None
            } else {
                Some((chain[i - 1].text.clone(), chain[i - 1].count))
            };
            let o = &mut chain[i];
            let repeat = prev
                .as_ref()
                .is_some_and(|(p, _)| decide(p, &o.text, o.closed));
            // a repeat that was noticed while the over was being sent stays one until the over is finished (then the whole text decides)
            let sticky = o.count >= 2 && !o.closed;
            o.count = match (&prev, repeat || sticky) {
                (Some((_, c)), true) => c + 1,
                _ => 1,
            };
        }
    }

    /// The learner pressed "Show all": the rows that exist are not held any more (a new repeat later is).
    pub fn release(&mut self) {
        for (ch, chain) in &self.chans {
            if let Some(o) = chain.last() {
                self.released.insert(*ch, o.t_start);
            }
        }
    }

    /// The count of the over of `channel` that began at `t_start`, if it is a repeat (`n >= 2`).
    fn count_of(&self, channel: u32, t_start: f64) -> Option<u32> {
        self.chans
            .get(&channel)?
            .iter()
            .find(|o| o.t_start == t_start)
            .map(|o| o.count)
            .filter(|&n| n >= 2)
    }

    /// Marks the rows of `snap` (live or a replay): a row that is a repeat gets its count, and unless it was released all its text is hidden
    /// (`revealed: false`). The notes are in the order of the rows.
    pub fn apply(&self, snap: &mut LearnSnapshot) -> Vec<RowNote> {
        let released = self.released.get(&snap.channel).copied();
        snap.rows
            .iter_mut()
            .map(|row| {
                let repeat = self.count_of(snap.channel, row.t_start);
                let held = repeat.is_some() && released.is_none_or(|t| row.t_start > t);
                if held {
                    for it in &mut row.raw {
                        it.revealed = false;
                    }
                }
                RowNote { repeat, held }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(s: &str) -> Vec<char> {
        normalize(std::iter::once(s.to_string()))
    }

    #[test]
    fn similarity_is_one_for_the_same_text_and_falls_with_every_difference() {
        assert!((similarity(&n("CQ DE SP9ABC K"), &n("cq de sp9abc k")) - 1.0).abs() < 1e-12);
        // one letter in 11 is another
        let s = similarity(&n("CQ DE SP9ABC K"), &n("CQ DE SP9ABD K"));
        assert!((s - (1.0 - 1.0 / 11.0)).abs() < 1e-12, "{s}");
        // spaces and `?` do not count
        assert!((similarity(&n("CQ  DE"), &n("CQDE?")) - 1.0).abs() < 1e-12);
        assert_eq!(similarity(&[], &[]), 0.0);
        assert!(similarity(&n("ABC"), &n("XYZ")) < 1e-12);
    }

    use crate::reveal::{LearnItem, LearnRow};

    fn row(t: f64, text: &str) -> LearnRow {
        LearnRow {
            t_start: t,
            raw: text
                .chars()
                .map(|c| LearnItem {
                    text: c.to_string(),
                    confidence: 0.9,
                    alt: None,
                    revealed: true,
                })
                .collect(),
        }
    }

    fn snap(rows: Vec<LearnRow>) -> LearnSnapshot {
        LearnSnapshot { channel: 0, rows }
    }

    #[test]
    fn a_finished_over_is_a_repeat_at_seventy_percent_and_not_below() {
        let a = n("CQ CQ CQ DE SP9ABC SP9ABC K");
        assert!(decide(&a, &n("CQ CQ CQ DE SP9ABC SP9ABC K"), true));
        // two letters wrong of 21: 0.90
        assert!(decide(&a, &n("CQ CQ CQ BE SP9A8C SP9ABC K"), true));
        // another callsign: 0.43 (the measured worst case of different overs was 0.52)
        assert!(!decide(&a, &n("CQ CQ CQ DE DL1XYZ DL1XYZ K"), true));
        // too short to say
        assert!(!decide(&n("K"), &n("K"), true));
        assert!(!decide(&n("R R"), &n("R R"), true));
    }

    #[test]
    fn an_over_in_progress_is_a_repeat_by_its_beginning_but_not_by_the_common_cq() {
        let prev = n("CQ CQ CQ DE SP9ABC SP9ABC K");
        // 8 characters of the common beginning are nothing, 12 of the same are enough
        assert!(!decide(&prev, &n("CQCQCQDE"), false));
        assert!(decide(&prev, &n("CQ CQ CQ DE SP9A"), false));
        // the same CQ of another station: 12 characters at 0.75 are not enough
        assert!(!decide(&prev, &n("CQ CQ CQ DE DL1X"), false));
        assert!(!decide(&prev, &n("CQ CQ CQ DE DL1XYZ DL1"), false));
        // an over that is longer than the one before is compared whole
        assert!(!decide(
            &n("CQ DE SP9ABC K"),
            &n("CQ DE SP9ABC K CQ DE SP9ABC K CQ DE"),
            false
        ));
    }

    #[test]
    fn the_chain_counts_the_repeats_and_hides_them_until_show_all() {
        let call = "CQ CQ CQ DE SP9ABC SP9ABC K";
        let mut t = RepeatTracker::new();
        // the first over: no repeat
        let mut s = snap(vec![row(1.0, call)]);
        t.observe_live(&s);
        assert_eq!(t.apply(&mut s)[0], RowNote::default());
        assert!(s.rows[0].raw.iter().all(|i| i.revealed));
        // the second over is being sent: a repeat from 12 characters on
        let mut s = snap(vec![row(1.0, call), row(10.0, "CQ CQ CQ DE SP9A")]);
        t.observe_live(&s);
        let notes = t.apply(&mut s);
        assert_eq!(
            notes[1],
            RowNote {
                repeat: Some(2),
                held: true
            }
        );
        assert!(s.rows[1].raw.iter().all(|i| !i.revealed), "hidden until R");
        assert!(
            s.rows[0].raw.iter().all(|i| i.revealed),
            "the first is not touched"
        );
        // the third: the count goes on; a replay snapshot with a shorter row is held too
        let mut s = snap(vec![row(1.0, call), row(10.0, call), row(20.0, call)]);
        t.observe_live(&s);
        assert_eq!(
            t.apply(&mut s).iter().map(|n| n.repeat).collect::<Vec<_>>(),
            vec![None, Some(2), Some(3)]
        );
        let mut early = snap(vec![row(1.0, call), row(10.0, call), row(20.0, "CQ")]);
        assert!(t.apply(&mut early)[2].held);
        // "Show all": the rows that exist are not held, the count stays; a later repeat is held again
        t.release();
        let mut s = snap(vec![row(1.0, call), row(10.0, call), row(20.0, call)]);
        let notes = t.apply(&mut s);
        assert_eq!((notes[2].repeat, notes[2].held), (Some(3), false));
        assert!(s.rows[2].raw.iter().all(|i| i.revealed));
        let mut s = snap(vec![row(10.0, call), row(20.0, call), row(30.0, call)]);
        t.observe_live(&s);
        let notes = t.apply(&mut s);
        assert_eq!((notes[2].repeat, notes[2].held), (Some(4), true));
    }

    #[test]
    fn different_overs_are_no_repeat_and_the_memory_is_bounded() {
        let mut t = RepeatTracker::new();
        let overs = [
            "CQ CQ DE SP9ABC SP9ABC K",
            "SP9ABC DE DL1XYZ DL1XYZ K",
            "DL1XYZ DE SP9ABC UR 5NN 5NN K",
            "SP9ABC DE DL1XYZ R TNX UR 579 BK",
        ];
        let mut s = snap(
            overs
                .iter()
                .enumerate()
                .map(|(i, o)| row(i as f64 * 10.0, o))
                .collect::<Vec<_>>()[1..]
                .to_vec(),
        );
        t.observe_live(&s);
        assert!(t.apply(&mut s).iter().all(|n| n.repeat.is_none()));
        // 30 overs through one channel keep at most KEEP_OVERS; 20 channels keep at most MAX_CHANNELS
        for i in 0..30 {
            let mut one = snap(vec![row(100.0 + f64::from(i), "AAAA BBBB CCCC")]);
            t.observe_live(&one);
            t.apply(&mut one);
        }
        assert!(t.chans[&0].len() <= KEEP_OVERS);
        for ch in 1..20 {
            t.observe_live(&LearnSnapshot {
                channel: ch,
                rows: vec![row(0.0, "AAAA BBBB CCCC")],
            });
        }
        assert!(t.chans.len() <= MAX_CHANNELS);
        t.clear();
        assert!(t.chans.is_empty());
    }
}
