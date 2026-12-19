//! The rhythm of a DX station (T15.18): whom it just answered, where it says it listens, how
//! fast it works and when it calls again. A view over the words of the DX station's own signal;
//! it does not decode the pile-up and does not know on which frequency the station listens.

use crate::over::{Boundary, OverTracker};
use crate::wordfeed::{ChannelWords, Word};
use crate::words::{classify, masked_call_ok, WordKind};
use cw_core::decoder::DecodedChar;
use std::collections::BTreeMap;

pub use crate::over::PARAGRAPH_GAP_S;
/// The report after a callsign counts when it comes within this long, in the same paragraph.
pub const REPORT_WITHIN_S: f64 = 6.0;
/// The listening direction is valid this long.
pub const LISTEN_VALID_S: f64 = 300.0;
/// The rate counts the stations worked in this window.
pub const RATE_WINDOW_S: f64 = 180.0;
/// How many stations the list keeps.
pub const WORKED_KEPT: usize = 15;
/// A callsign that completes a fragment with a report comes within this many seconds of it.
pub const PARTIAL_COMPLETE_S: f64 = 60.0;
/// A callsign that corrects the one listed last comes within this many seconds of it.
pub const CORRECTION_S: f64 = 20.0;
/// The "free now" pill shows this long after a CQ, QRZ or TU (4 s since T39.48; was 2 s).
pub const FREE_SHOWN_S: f64 = 4.0;
/// Paragraphs with the same callsign needed to suggest it as the DX station.
pub const SUGGEST_AFTER: u32 = 3;

/// A station the DX answered.
#[derive(Clone, Debug, PartialEq)]
pub struct DxWorked {
    /// The callsign as heard (`SP9?` when only a part was).
    pub call: String,
    /// Stream time of the callsign.
    pub t: f64,
    /// Stream time of the start of the transmission the callsign is in: the time the text shows for its paragraph, and the
    /// one the list shows (L7-B4).
    pub t_start: f64,
    /// The callsign is incomplete (ends with `?`).
    pub partial: bool,
}

/// Where the DX station listens.
#[derive(Clone, Debug, PartialEq)]
pub struct DxListen {
    /// `UP`, `UP 2`, `DN 1`, `QSX 7040`, `EU`.
    pub text: String,
    /// Stream time of the word.
    pub t: f64,
}

/// What the card shows.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DxView {
    /// The last stations answered, oldest first (at most [`WORKED_KEPT`]).
    pub worked: Vec<DxWorked>,
    /// Where it listens, while the call is valid.
    pub listening: Option<DxListen>,
    /// Stations answered per minute over the last three minutes.
    pub rate_per_min: f32,
    /// Stream time of the last `CQ`, `QRZ` or `TU`.
    pub last_cq_or_qrz_t: Option<f64>,
    /// A callsign that looks like the DX station while none is set.
    pub suggest: Option<String>,
}

impl DxView {
    /// The rate as stations per hour (`78`), `None` while nothing was worked in the window (the card
    /// shows a dash then).
    pub fn rate_per_hour(&self) -> Option<u32> {
        (self.rate_per_min > 0.0).then(|| (self.rate_per_min * 60.0).round() as u32)
    }
}

/// The directional calls (`CQ EU`).
const DIRECTIONS: [&str; 7] = ["EU", "NA", "AS", "JA", "SA", "AF", "OC"];

#[derive(Clone, Debug)]
struct Pending {
    call: String,
    t: f64,
    t_start: f64,
    t_end: f64,
    partial: bool,
}

/// `new` is `old` with one letter of the suffix (after the last digit) changed: `G4XYZ` and `G4XYA` (the DX gave a report to a
/// misread callsign and read it again); a changed digit is another station.
fn is_suffix_correction(old: &str, new: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    if a.len() != b.len() || a == b {
        return false;
    }
    let suffix_from = a
        .iter()
        .rposition(|c| c.is_ascii_digit())
        .map_or(0, |i| i + 1);
    let diff: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
    diff.len() == 1
        && diff[0] >= suffix_from
        && a[diff[0]].is_ascii_alphabetic()
        && b[diff[0]].is_ascii_alphabetic()
}

/// A number after `UP`: `2`, `0.5`, `1-3`.
fn is_up_number(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == '-')
        && text.chars().any(|c| c.is_ascii_digit())
        && !text.starts_with('-')
        && !text.ends_with('-')
}

/// `UP5`, `DN10`: the direction and the number it is glued to.
fn split_up_word(text: &str) -> Option<(&str, &str)> {
    let (head, n) = text.split_at_checked(2)?;
    (matches!(head, "UP" | "DN")
        && !n.is_empty()
        && n.len() <= 3
        && n.bytes().all(|b| b.is_ascii_digit()))
    .then_some((head, n))
}

/// Follows the words of the DX station.
#[derive(Clone, Debug, Default)]
pub struct DxWatch {
    dx_call: Option<String>,
    words: ChannelWords,
    worked: Vec<DxWorked>,
    /// Times of the stations worked in the last [`RATE_WINDOW_S`]: trimmed by time, not by
    /// count, so that the rate is not capped by [`WORKED_KEPT`].
    worked_times: Vec<f64>,
    /// The callsign after `DE` in the latest paragraph with a CQ or QRZ (a hint at once).
    cq_hint: Option<String>,
    listening: Option<DxListen>,
    last_cq: Option<f64>,
    pending: Option<Pending>,
    /// A fragment of a callsign that got a report (`DL5? 5NN`) without the fragment's `?`, and when.
    partial_report: Option<(String, f64)>,
    /// Where a paragraph begins (pauses and RTTY line breaks, `crate::over`).
    over: OverTracker,
    para: u32,
    /// Stream time of the first word of the current paragraph.
    para_start: f64,
    para_has_cq: bool,
    prev_word: Option<String>,
    /// The word before the previous one (`NA ONLY UP`).
    prev2_word: Option<String>,
    /// A range `UP 5` waits for `TO <n>`: the text so far and when it ended.
    up_to: Option<(String, f64)>,
    up_open: Option<(String, f64)>,
    seen_calls: BTreeMap<String, (u32, u32)>,
}

/// The callsign a word stands for and whether it is partial; `masked` is the word with its
/// low-confidence characters replaced by `?`, which must still hold a known digit and letter.
fn call_of(text: &str, masked: &str) -> Option<(String, bool)> {
    if !masked_call_ok(masked) {
        return None;
    }
    if let Some(stem) = text.strip_suffix('?') {
        let ok = stem.len() >= 3
            && stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '/')
            && stem.chars().any(|c| c.is_ascii_digit())
            && stem.chars().any(|c| c.is_ascii_alphabetic());
        return ok.then(|| (text.to_string(), true));
    }
    (classify(text) == WordKind::Call).then(|| (text.to_string(), false))
}

impl DxWatch {
    /// A watch for the station `dx_call` (its own callsign is never in the list).
    pub fn new(dx_call: Option<String>) -> Self {
        DxWatch {
            dx_call: dx_call
                .map(|c| c.trim().to_uppercase())
                .filter(|c| !c.is_empty()),
            over: OverTracker::new(),
            ..DxWatch::default()
        }
    }

    /// Another DX callsign; the lists are kept.
    pub fn set_dx_call(&mut self, dx_call: Option<String>) {
        self.dx_call = dx_call
            .map(|c| c.trim().to_uppercase())
            .filter(|c| !c.is_empty());
    }

    /// The DX callsign the watch knows (upper case), if any.
    pub fn dx_call(&self) -> Option<&str> {
        self.dx_call.as_deref()
    }

    /// One decoded character.
    pub fn push(&mut self, channel: u32, ch: &DecodedChar) {
        for w in self.words.push(channel, ch) {
            self.word_on(&w);
        }
        // the word after an RTTY line break starts a paragraph (L8-a8, as the alarms do), so the time of a worked station follows the
        // line it is on
        if ch.line_break {
            self.over.line_break(ch.time_s);
        }
    }

    /// The key silence of `channel` for its word feed (T38.6, [`ChannelWords::set_key_silence`]).
    pub fn set_key_silence(&mut self, channel: u32, silence_s: Option<f64>) {
        self.words.set_key_silence(channel, silence_s);
    }

    /// Stream time advanced.
    pub fn tick(&mut self, now_s: f64) {
        for (_, w) in self.words.tick(now_s) {
            self.word_on(&w);
        }
    }

    /// A channel closed.
    pub fn end_channel(&mut self, channel: u32) {
        if let Some(w) = self.words.end_channel(channel) {
            self.word_on(&w);
        }
    }

    /// A word of `channel`.
    fn word_on(&mut self, w: &Word) {
        let b = self.over.advance(w.t_start, w.t_end);
        self.word(w, b);
    }

    /// The view at stream time `now_s`.
    pub fn view(&self, now_s: f64) -> DxView {
        let recent = self
            .worked_times
            .iter()
            .filter(|&&t| now_s - t <= RATE_WINDOW_S && t <= now_s)
            .count();
        let suggest = if self.dx_call.is_none() {
            self.seen_calls
                .iter()
                .filter(|(_, (n, _))| *n >= SUGGEST_AFTER)
                .max_by_key(|(_, (n, _))| *n)
                .map(|(c, _)| c.clone())
                .or_else(|| self.cq_hint.clone())
        } else {
            None
        };
        DxView {
            worked: self.worked.clone(),
            listening: self
                .listening
                .clone()
                .filter(|l| now_s - l.t <= LISTEN_VALID_S),
            rate_per_min: (recent as f64 / (RATE_WINDOW_S / 60.0)) as f32,
            last_cq_or_qrz_t: self.last_cq,
            suggest,
        }
    }

    fn is_dx(&self, call: &str) -> bool {
        self.dx_call.as_deref() == Some(call)
    }

    fn word(&mut self, w: &Word, b: Boundary) {
        // a new paragraph by a pause forgets what the old one left open; one by a line break only moves the start (as before
        // the tracker of `crate::over` took over)
        self.para_start = b.paragraph_start;
        if b.by_pause {
            self.para += 1;
            self.para_has_cq = false;
            self.pending = None;
            self.prev_word = None;
            self.prev2_word = None;
            self.up_to = None;
            self.up_open = None;
        }
        let prev = self.prev_word.replace(w.text.clone());
        let prev2 = std::mem::replace(&mut self.prev2_word, prev.clone());
        let text = w.text.as_str();
        // `UP 5 TO 10`: the second number of a range
        if let Some((so_far, t)) = self.up_to.take() {
            if text == "TO" && w.t_start - t <= 3.0 {
                self.up_to = Some((format!("{so_far} TO"), w.t_end));
                return;
            }
            if let Some(head) = so_far.strip_suffix(" TO") {
                if is_up_number(text) && w.t_start - t <= 3.0 {
                    self.listening = Some(DxListen {
                        text: format!("{head} TO {text}"),
                        t: w.t_end,
                    });
                    return;
                }
            }
        }
        // a number after UP / DN / QSX completes the direction (`UP 2`, `UP 1-3`, `UP 5 TO 10`)
        if let Some((head, t)) = self.up_open.take() {
            if is_up_number(text) && w.t_start - t <= 3.0 {
                let full = format!("{head} {text}");
                self.listening = Some(DxListen {
                    text: full.clone(),
                    t: w.t_end,
                });
                self.up_to = Some((full, w.t_end));
                return;
            }
        }
        // `UP5` is the direction and a number, not a callsign
        if let Some((head, n)) = split_up_word(text) {
            let head = self.region_head(head, prev.as_deref(), prev2.as_deref());
            self.listening = Some(DxListen {
                text: format!("{head} {n}"),
                t: w.t_end,
            });
            self.up_to = Some((format!("{head} {n}"), w.t_end));
            return;
        }
        match text {
            "CQ" | "QRZ" => {
                self.last_cq = Some(w.t_end);
                self.para_has_cq = true;
                return;
            }
            "TU" => {
                self.last_cq = Some(w.t_end);
                // `DL5? 5NN`, then `DL5XX TU`: the full callsign that fits the fragment is the station that was worked (PD-5)
                if let (Some(p), Some((prefix, t))) =
                    (self.pending.take(), self.partial_report.take())
                {
                    if !p.partial
                        && w.t_start - p.t_end <= REPORT_WITHIN_S
                        && p.t - t <= PARTIAL_COMPLETE_S
                        && p.call.starts_with(&prefix)
                    {
                        self.push_worked(p);
                    }
                }
                return;
            }
            "UP" | "DN" | "QSX" | "QRX" => {
                // `EU UP`, `NA ONLY UP`: the region the DX listens to goes in front
                let head = self.region_head(text, prev.as_deref(), prev2.as_deref());
                // a bare `UP` does not erase the `UP 2` that is known: it only renews it
                let keep = self.listening.as_ref().is_some_and(|l| {
                    w.t_end - l.t <= LISTEN_VALID_S && l.text.starts_with(&format!("{head} "))
                });
                if keep {
                    if let Some(l) = self.listening.as_mut() {
                        l.t = w.t_end;
                    }
                } else {
                    self.listening = Some(DxListen {
                        text: head.clone(),
                        t: w.t_end,
                    });
                }
                self.up_open = Some((head, w.t_end));
                // a callsign right before UP is a candidate for the DX station
                if let Some((c, false)) = prev.as_deref().and_then(|p| call_of(p, p)) {
                    self.note_call(&c);
                }
                return;
            }
            d if DIRECTIONS.contains(&d) && self.para_has_cq => {
                self.listening = Some(DxListen {
                    text: d.to_string(),
                    t: w.t_end,
                });
                return;
            }
            _ => {}
        }
        if classify(text) == WordKind::Report {
            if let Some(p) = self.pending.take() {
                // a callsign with a question mark is a question with a report, not a QSO: it is not listed (L8-d9); the full
                // callsign that follows with a TU completes it (PD-5)
                if p.partial {
                    self.partial_report = Some((p.call.trim_end_matches('?').to_string(), p.t));
                } else if w.t_start - p.t_end <= REPORT_WITHIN_S {
                    self.push_worked(p);
                }
            }
            return;
        }
        if let Some((call, partial)) = call_of(text, &w.masked) {
            if prev.as_deref() == Some("DE") && !partial {
                self.note_call(&call);
                if self.para_has_cq {
                    // `CQ DE ZL7DX`: a station that calls CQ is a candidate at once
                    self.cq_hint = Some(call.clone());
                }
            }
            if !self.is_dx(&call) && prev.as_deref() != Some("DE") {
                self.pending = Some(Pending {
                    call,
                    t: w.t_end,
                    t_start: self.para_start,
                    t_end: w.t_end,
                    partial,
                });
            }
        }
    }

    /// Lists a worked station; a callsign one letter off the one listed last, within [`CORRECTION_S`] seconds, is the DX
    /// station's correction of it and replaces it (PD-5).
    fn push_worked(&mut self, p: Pending) {
        if let Some(last) = self.worked.last() {
            if p.t - last.t <= CORRECTION_S && is_suffix_correction(&last.call, &p.call) {
                self.worked.pop();
                self.worked_times.pop();
            }
        }
        self.worked.push(DxWorked {
            call: p.call,
            t: p.t,
            t_start: p.t_start,
            partial: p.partial,
        });
        self.worked_times.push(p.t);
        let newest = p.t;
        self.worked_times.retain(|&t| newest - t <= RATE_WINDOW_S);
        let n = self.worked.len();
        if n > WORKED_KEPT {
            self.worked.drain(..n - WORKED_KEPT);
        }
    }

    /// `UP` with the region word(s) in front of it: `EU UP`, `NA ONLY UP`; `head` alone otherwise.
    fn region_head(&self, head: &str, prev: Option<&str>, prev2: Option<&str>) -> String {
        match (prev2, prev) {
            (Some(r), Some("ONLY")) if DIRECTIONS.contains(&r) => format!("{r} ONLY {head}"),
            (_, Some(r)) if DIRECTIONS.contains(&r) => format!("{r} {head}"),
            _ => head.to_string(),
        }
    }

    fn note_call(&mut self, call: &str) {
        let para = self.para;
        let e = self
            .seen_calls
            .entry(call.to_string())
            .or_insert((0, u32::MAX));
        if e.1 != para {
            e.0 += 1;
            e.1 = para;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wordfeed::tests::feed_chars;

    fn watch(dx: Option<&str>, parts: &[(f64, &str)]) -> DxWatch {
        let mut d = DxWatch::new(dx.map(String::from));
        let mut feed = ChannelWords::new();
        for (t0, text) in parts {
            for w in feed_chars(&mut feed, 0, *t0, text) {
                d.word_on(&w);
            }
        }
        if let Some(w) = feed.end_channel(0) {
            d.word_on(&w);
        }
        d
    }

    #[test]
    fn the_time_of_a_worked_station_follows_an_rtty_line_break() {
        // L8-a8: the callsign after an RTTY line break starts its own paragraph (as the alarms); without the break the
        // same words are one paragraph, and the station is listed from the start of `CQ`
        let run = |with_break: bool| {
            let mut d = DxWatch::new(Some("ZL7DX".into()));
            for (i, t) in cw_core::token::encode("CQ TEST")
                .unwrap()
                .into_iter()
                .enumerate()
            {
                d.push(0, &DecodedChar::new(t, 10.0 + 0.1 * i as f64, 0.9));
            }
            let brk = if with_break {
                DecodedChar::line_break(10.8, 0.9)
            } else {
                DecodedChar::new(cw_core::token::SPACE, 10.8, 0.9)
            };
            d.push(0, &brk);
            for (i, t) in cw_core::token::encode("SP9XYZ 5NN")
                .unwrap()
                .into_iter()
                .enumerate()
            {
                d.push(0, &DecodedChar::new(t, 11.0 + 0.1 * i as f64, 0.9));
            }
            d.push(0, &DecodedChar::new(cw_core::token::SPACE, 12.5, 0.9));
            d.view(30.0).worked
        };
        let joined = run(false);
        assert_eq!(joined.len(), 1, "{joined:?}");
        assert!((joined[0].t_start - 10.0).abs() < 0.05, "{joined:?}");
        let broken = run(true);
        assert_eq!(broken.len(), 1, "{broken:?}");
        assert!((broken[0].t_start - 11.0).abs() < 0.05, "{broken:?}");
    }

    #[test]
    fn a_callsign_followed_by_a_report_is_worked() {
        let d = watch(Some("ZL7DX"), &[(1.0, "SP9XYZ 5NN ")]);
        let v = d.view(5.0);
        assert_eq!(v.worked.len(), 1);
        assert_eq!(v.worked[0].call, "SP9XYZ");
        assert!(!v.worked[0].partial);
    }

    #[test]
    fn the_time_of_a_worked_station_in_the_list_is_the_start_of_its_transmission() {
        // L7-B4: `UP CQ DE ZL7DX` is one transmission, the callsign comes later in it; the list shows the time of the start
        let d = watch(Some("ZL7DX"), &[(30.0, "UP "), (31.0, "SP9XYZ 5NN ")]);
        let w = &d.view(60.0).worked[0];
        assert!((w.t_start - 30.0).abs() < 0.5, "{w:?}");
        assert!(w.t > w.t_start + 1.0, "{w:?}");
        // another paragraph, another start
        let d = watch(Some("ZL7DX"), &[(10.0, "QRZ "), (40.0, "SP9XYZ 5NN ")]);
        let w = &d.view(80.0).worked[0];
        assert!((w.t_start - 40.0).abs() < 0.5, "{w:?}");
    }

    #[test]
    fn the_watch_tells_its_dx_callsign() {
        let mut d = DxWatch::new(Some(" zl7dx ".into()));
        assert_eq!(d.dx_call(), Some("ZL7DX"));
        d.set_dx_call(None);
        assert_eq!(d.dx_call(), None);
    }

    #[test]
    fn a_callsign_ending_with_a_question_mark_is_partial() {
        // L8-d9: a partial callsign with a report is not a worked station (changed from listing it dimmed)
        let v = watch(Some("ZL7DX"), &[(1.0, "SP9? 5NN ")]).view(5.0);
        assert!(v.worked.is_empty(), "{:?}", v.worked);
        let v = watch(Some("ZL7DX"), &[(1.0, "SP9? 5NN "), (5.0, "SP9XYZ 5NN ")]).view(9.0);
        assert_eq!(v.worked.len(), 1);
        assert_eq!(v.worked[0].call, "SP9XYZ");
    }

    #[test]
    fn a_fragment_with_a_report_is_completed_by_the_full_callsign_with_tu() {
        // PD-5: the commonest course with an expedition: `DL5? 5NN`, then `DL5XX TU`
        let v = watch(Some("ZL7DX"), &[(1.0, "DL5? 5NN "), (6.0, "DL5XX TU ")]).view(9.0);
        assert_eq!(v.worked.len(), 1, "{:?}", v.worked);
        assert_eq!(v.worked[0].call, "DL5XX");
        // a callsign with TU that fits no fragment is nothing
        let v = watch(Some("ZL7DX"), &[(1.0, "DL5? 5NN "), (6.0, "OK1ABC TU ")]).view(9.0);
        assert!(v.worked.is_empty(), "{:?}", v.worked);
        // the DX corrects the callsign it gave a report to: the corrected one replaces the old entry
        let v = watch(Some("ZL7DX"), &[(1.0, "G4XYZ 5NN "), (8.0, "G4XYA 5NN ")]).view(12.0);
        assert_eq!(v.worked.len(), 1, "{:?}", v.worked);
        assert_eq!(v.worked[0].call, "G4XYA");
        // two different stations stay two
        let v = watch(Some("ZL7DX"), &[(1.0, "G4XYZ 5NN "), (8.0, "OK1ABC 5NN ")]).view(12.0);
        assert_eq!(v.worked.len(), 2);
    }

    #[test]
    fn a_word_without_a_known_digit_is_not_worked() {
        use cw_core::token::{encode, SPACE};
        // `TU5` whose `5` is unsure reads `TU?`: not a callsign (R-J.2); a sure `5` is one
        for (conf, worked) in [(0.3f32, 0usize), (0.9, 1)] {
            let mut d = DxWatch::new(Some("ZL7DX".into()));
            let mut feed = ChannelWords::new();
            let mut words = Vec::new();
            for (i, c) in "TU5 5NN ".chars().enumerate() {
                let tok = if c == ' ' {
                    SPACE
                } else {
                    encode(&c.to_string()).unwrap()[0]
                };
                let k = if i == 2 { conf } else { 0.9 };
                words.extend(feed.push(0, &DecodedChar::new(tok, 1.0 + 0.1 * i as f64, k)));
            }
            for w in &words {
                d.word_on(w);
            }
            assert_eq!(d.view(5.0).worked.len(), worked, "conf {conf}");
        }
    }

    #[test]
    fn the_report_must_follow_in_the_same_paragraph_within_six_seconds() {
        // a pause of 3 s starts a new paragraph, so the report does not belong to the call
        let v = watch(Some("ZL7DX"), &[(1.0, "SP9XYZ "), (6.0, "5NN ")]).view(10.0);
        assert!(v.worked.is_empty());
        // seven seconds inside one paragraph (no gap of 3 s) are also too long
        let v = watch(
            Some("ZL7DX"),
            &[
                (1.0, "SP9XYZ "),
                (3.5, "TEST "),
                (6.0, "TEST "),
                (8.5, "5NN "),
            ],
        )
        .view(12.0);
        assert!(v.worked.is_empty());
    }

    #[test]
    fn the_dx_station_is_never_in_the_list() {
        let v = watch(Some("ZL7DX"), &[(1.0, "ZL7DX 5NN ")]).view(5.0);
        assert!(v.worked.is_empty());
    }

    #[test]
    fn up_and_a_number_say_where_it_listens_and_expire_after_five_minutes() {
        let d = watch(Some("ZL7DX"), &[(1.0, "UP 2 ")]);
        let l = d.view(10.0).listening.unwrap();
        assert_eq!(l.text, "UP 2");
        assert!(d.view(1.0 + LISTEN_VALID_S - 1.0).listening.is_some());
        assert!(d.view(1.0 + LISTEN_VALID_S + 5.0).listening.is_none());
        let d = watch(Some("ZL7DX"), &[(1.0, "UP ")]);
        assert_eq!(d.view(5.0).listening.unwrap().text, "UP");
        let d = watch(Some("ZL7DX"), &[(1.0, "CQ EU ")]);
        assert_eq!(d.view(5.0).listening.unwrap().text, "EU");
    }

    #[test]
    fn the_listening_line_knows_ranges_regions_qrx_and_glued_numbers() {
        // PD-2: the forms of a pile-up
        let text = |parts: &[(f64, &str)]| {
            watch(Some("ZL7DX"), parts)
                .view(20.0)
                .listening
                .map(|l| l.text)
        };
        assert_eq!(text(&[(1.0, "UP 1-3 ")]).as_deref(), Some("UP 1-3"));
        assert_eq!(text(&[(1.0, "UP 5 TO 10 ")]).as_deref(), Some("UP 5 TO 10"));
        assert_eq!(text(&[(1.0, "EU UP 2 ")]).as_deref(), Some("EU UP 2"));
        assert_eq!(text(&[(1.0, "NA ONLY UP ")]).as_deref(), Some("NA ONLY UP"));
        assert_eq!(text(&[(1.0, "QRX ")]).as_deref(), Some("QRX"));
        assert_eq!(text(&[(1.0, "UP5 ")]).as_deref(), Some("UP 5"));
        assert_eq!(text(&[(1.0, "DN1 ")]).as_deref(), Some("DN 1"));
        // a bare UP does not erase the UP 2 that is known
        assert_eq!(
            text(&[(1.0, "UP 2 "), (8.0, "TU UP ")]).as_deref(),
            Some("UP 2")
        );
        // another number does
        assert_eq!(
            text(&[(1.0, "UP 2 "), (8.0, "UP 3 ")]).as_deref(),
            Some("UP 3")
        );
        // the glued form is no station that was worked
        let v = watch(Some("ZL7DX"), &[(1.0, "UP5 5NN ")]).view(9.0);
        assert!(v.worked.is_empty(), "{:?}", v.worked);
        assert_eq!(crate::words::classify("UP5"), crate::words::WordKind::Plain);
    }

    #[test]
    fn tu_and_cq_and_qrz_mark_the_time_to_call() {
        let d = watch(Some("ZL7DX"), &[(1.0, "TU UP ")]);
        let v = d.view(5.0);
        assert!(v.last_cq_or_qrz_t.is_some());
        assert_eq!(v.listening.unwrap().text, "UP");
        assert!(watch(None, &[(1.0, "QRZ ")])
            .view(5.0)
            .last_cq_or_qrz_t
            .is_some());
        assert!(watch(None, &[(1.0, "SP9XYZ 5NN ")])
            .view(5.0)
            .last_cq_or_qrz_t
            .is_none());
    }

    #[test]
    fn six_stations_in_three_minutes_make_two_per_minute() {
        let parts: Vec<(f64, String)> = (0..6)
            .map(|i| (10.0 + 25.0 * i as f64, format!("SP{i}XYZ 5NN ")))
            .collect();
        let refs: Vec<(f64, &str)> = parts.iter().map(|(t, s)| (*t, s.as_str())).collect();
        let d = watch(Some("ZL7DX"), &refs);
        let v = d.view(170.0);
        assert_eq!(v.worked.len(), 6);
        assert!((v.rate_per_min - 2.0).abs() < 1e-6, "{}", v.rate_per_min);
        // after the window they no longer count
        assert!(d.view(400.0).rate_per_min < 1e-6);
    }

    #[test]
    fn the_rate_is_not_capped_by_the_length_of_the_list() {
        // 30 stations in 3 minutes: 10 per minute, although the list keeps 15
        let parts: Vec<(f64, String)> = (0..30)
            .map(|i| (10.0 + 5.0 * i as f64, format!("SP{}XYZ 5NN ", i % 10)))
            .collect();
        let refs: Vec<(f64, &str)> = parts.iter().map(|(t, s)| (*t, s.as_str())).collect();
        let v = watch(Some("ZL7DX"), &refs).view(160.0);
        assert_eq!(v.worked.len(), WORKED_KEPT);
        assert!((v.rate_per_min - 10.0).abs() < 1e-6, "{}", v.rate_per_min);
    }

    #[test]
    fn the_call_after_de_in_a_cq_paragraph_is_suggested_at_once() {
        let parts = [(1.0, "CQ DX DE ZL7DX ZL7DX ")];
        let v = watch(None, &parts).view(10.0);
        assert_eq!(v.suggest.as_deref(), Some("ZL7DX"));
        // not when the DX call is known, and not without a CQ in the paragraph
        assert_eq!(watch(Some("ZL7DX"), &parts).view(10.0).suggest, None);
        assert_eq!(
            watch(None, &[(1.0, "K3ABC DE ZL7DX ")]).view(10.0).suggest,
            None
        );
        // a new paragraph without CQ does not carry the hint over to another call
        let v = watch(None, &[(1.0, "CQ DE ZL7DX K "), (20.0, "K3ABC DE JA1ABC ")]).view(30.0);
        assert_eq!(v.suggest.as_deref(), Some("ZL7DX"));
    }

    #[test]
    fn the_list_keeps_the_last_fifteen() {
        let parts: Vec<(f64, String)> = (0..20)
            .map(|i| (10.0 + 10.0 * i as f64, format!("SP{}XYZ 5NN ", i % 10)))
            .collect();
        let refs: Vec<(f64, &str)> = parts.iter().map(|(t, s)| (*t, s.as_str())).collect();
        let v = watch(Some("ZL7DX"), &refs).view(250.0);
        assert_eq!(v.worked.len(), WORKED_KEPT);
        assert!((v.worked.last().unwrap().t - v.worked[0].t) > 0.0);
    }

    #[test]
    fn three_paragraphs_with_the_same_call_after_de_suggest_it_only_without_a_dx_call() {
        let parts = [
            (1.0, "CQ DE ZL7DX K "),
            (20.0, "CQ DE ZL7DX K "),
            (40.0, "QRZ DE ZL7DX "),
        ];
        assert_eq!(
            watch(None, &parts).view(50.0).suggest.as_deref(),
            Some("ZL7DX")
        );
        assert_eq!(watch(Some("ZL7DX"), &parts).view(50.0).suggest, None);
        // a call before UP counts too
        let parts = [(1.0, "ZL7DX UP "), (20.0, "ZL7DX UP "), (40.0, "ZL7DX UP ")];
        assert_eq!(
            watch(None, &parts).view(50.0).suggest.as_deref(),
            Some("ZL7DX")
        );
        // two are not enough
        assert_eq!(watch(None, &parts[..2]).view(50.0).suggest, None);
    }

    #[test]
    fn push_and_tick_work_like_the_words() {
        let mut d = DxWatch::new(Some("ZL7DX".into()));
        for (i, tok) in cw_core::token::encode("JA1ABC 5NN")
            .unwrap()
            .into_iter()
            .enumerate()
        {
            d.push(0, &DecodedChar::new(tok, 1.0 + 0.1 * i as f64, 0.9));
        }
        d.tick(2.5);
        d.tick(4.0);
        assert_eq!(d.view(4.0).worked.len(), 1);
        d.end_channel(0);
    }

    #[test]
    fn the_rate_is_given_per_hour_and_is_none_without_data() {
        let none = DxView::default();
        assert_eq!(none.rate_per_hour(), None);
        let v = DxView {
            rate_per_min: 1.3,
            ..DxView::default()
        };
        assert_eq!(v.rate_per_hour(), Some(78));
        let slow = DxView {
            rate_per_min: 0.34,
            ..DxView::default()
        };
        assert_eq!(slow.rate_per_hour(), Some(20));
    }
}
