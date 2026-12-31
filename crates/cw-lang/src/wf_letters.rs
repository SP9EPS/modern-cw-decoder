//! Letters on the waterfall (FUNC6.2): which decoded letters stand on the horizontal picture, and where. Shared by the program and
//! the page (through `cw-web`); pure: no drawing and no clock.
//!
//! [`LetterLog`] keeps the letters of the last [`KEEP_S`] seconds with the stream time of their middle; [`LetterLog::layout`] places
//! them on one picture. It counts in columns of the picture, not in seconds: after a change of the speed, columns of two lengths stand
//! side by side. [`ColumnTimes`] is the side of the picture: when each of its columns began. The speed of a station, from which the
//! middle of a letter follows, is measured on the distances between its letters.
//!
//! The rules and their thresholds were written down before the code (`docs/QUESTIONS.md`, "2026-12-23 — FUNC6.2" and the changes after the
//! UX review, "2026-12-23 — FUNC6.3"). The letters lie on the trace of their station, so that nobody takes them for those of a neighbour.
//! The signal matters more than the letters: where there is no room, there are fewer letters, not tighter ones. A letter goes to its place
//! or, when the one before it is in the way, to the right, and the letters before it give way by half of the overlap. The letters are
//! placed in the order they were read and only from what was known then, so a letter that is already shown does not jump: what comes later
//! moves it by at most [`MAX_SHIFT`] of a width. Only a word that has nowhere to go disappears, and always the whole word.
//!
//! The vertical picture (FUNC6.4) is too slow for letters on the traces: it shows whole words beside them, [`LetterLog::lines`].

mod lines;
pub use lines::{line_places, LineLetter, LineView, LineWord, PictureLine, LINE_H, LINE_TOP};

use crate::alert::Highlight;
use crate::over::RowTracker;
use crate::owncall::OwnCallKind;
use crate::revised::match_map;
use crate::turns::{FastTurns, TextTurns};
use crate::wordfeed::WordEnds;
use crate::words::{classify_masked, mask_low_confidence, WordKind, CALL_MIN_CONF};
use cw_core::decoder::DecodedChar;
use cw_core::morse::{dit_seconds, pattern};
use cw_core::token::{token_str, SPACE};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

/// How long a letter is kept, seconds: more than the slowest picture shows (256 columns at one column a second).
pub const KEEP_S: f64 = 300.0;
/// The speed taken for a station before two letters of a word were read from it, WPM.
pub const DEFAULT_WPM: f64 = 25.0;
/// The length of a dot of a station is the median of what the distances between its last letters say, so many of them.
const SPEED_LETTERS: usize = 7;
/// The lengths of a dot believed, seconds: 60 to 5 WPM.
pub(crate) const DOT_LIMITS_S: (f64, f64) = (0.02, 0.24);
/// The pause between two letters of a word, dots.
const LETTER_GAP_DOTS: f64 = 3.0;
/// The neural decoder stamps a letter this many dots after its end (measured: `docs/results/func6-czas-liter.md`).
pub const STAMP_LAG_DOTS: f64 = 3.0;
/// It stamps the last letter of a word later than that, unevenly, but the space after the word evenly: so many dots after the end of that
/// letter (measured: `docs/results/func6-uklad-liter.md`).
const SPACE_LAG_DOTS: f64 = 8.0;
/// The last letter of a word is moved to its signal by at most so many dots when the space comes.
const LATE_LIMIT_DOTS: f64 = 4.0;
/// The length taken for a token without a Morse code, dots.
const UNKNOWN_DOTS: f64 = 9.0;

/// The free space between two words, in widths of a letter (inside a word the letters stand side by side).
pub const WORD_GAP: f64 = 0.6;
/// The part of an overlap that the letters before it take; the new letter takes the rest.
const SHARE_LEFT: f64 = 0.5;
/// A letter that is shown is moved by later letters by at most this many widths in total.
pub const MAX_SHIFT: f64 = 0.5;
/// A word whose first letter lies under the one before it by more than this many widths is not shown at all.
pub const START_LIMIT: f64 = 1.0;
/// A letter may stand at most this many widths to the right of its signal; past that its whole word disappears.
pub const LIMIT: f64 = 2.0;
/// The free space between the words of two stations on the same height, in widths of a letter.
const STATION_GAP: f64 = 0.3;
/// Words this much older than the left edge still take part in the choice between close stations, so that a word leaving the
/// picture does not change what is shown on it, seconds.
const EDGE_S: f64 = 30.0;
/// The speed of a picture that did not tell its own, columns a second.
const DEFAULT_SPEED: f64 = 8.0;
/// Two times closer than this are the same, seconds.
const EPS_S: f64 = 1e-9;

/// When the decoder stamps a letter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stamp {
    /// Just after the end of the letter (the neural decoder).
    #[default]
    AfterEnd,
    /// At the start of its first element (the classic decoder).
    Start,
}

/// The length of a letter in dots, from its first element to its last (`E` 1, `T` 3, `0` 19).
pub fn length_dots(token: u8) -> f64 {
    match pattern(token) {
        Some(p) if !p.is_empty() => {
            let marks: usize = p.chars().map(|c| if c == '-' { 3 } else { 1 }).sum();
            (marks + p.len() - 1) as f64
        }
        _ => UNKNOWN_DOTS,
    }
}

/// The stream time of the middle of a letter that the decoder stamped at `time_s`, keyed with dots of `dot_s` seconds.
pub fn middle_s(token: u8, time_s: f64, dot_s: f64, stamp: Stamp) -> f64 {
    let half = length_dots(token) / 2.0;
    match stamp {
        Stamp::AfterEnd => time_s - (STAMP_LAG_DOTS + half) * dot_s,
        Stamp::Start => time_s + half * dot_s,
    }
}

/// One letter of the log.
#[derive(Clone, Copy, Debug)]
struct Letter {
    token: u8,
    /// The stamp of the decoder, by which the alarms and the revisions find the letter.
    time_s: f64,
    /// The middle of the letter; set when it was read and never changed.
    at_s: f64,
    /// How much earlier the middle really was, seconds: known when the space after the letter came.
    late_s: f64,
    conf: f32,
    freq_hz: f64,
}

impl Letter {
    /// With a confidence below `unreadable_below` a `?` stands in its place.
    fn unread(&self, unreadable_below: Option<f32>) -> bool {
        unreadable_below.is_some_and(|t| self.conf < t)
    }

    fn text(&self, unreadable_below: Option<f32>) -> &'static str {
        if self.unread(unreadable_below) {
            return "?";
        }
        token_str(self.token).unwrap_or("?")
    }
}

#[derive(Clone, Copy, Debug)]
enum Item {
    Letter(Letter),
    /// A space or a pause of the text: the next letter begins a word.
    Gap(f64),
}

impl Item {
    fn time_s(&self) -> f64 {
        match self {
            Item::Letter(l) => l.time_s,
            Item::Gap(t) => *t,
        }
    }
}

/// A stretch of the text as the context revised it.
#[derive(Clone, Debug)]
struct Revised {
    t_start: f64,
    t_end: f64,
    items: Vec<Item>,
}

impl Revised {
    fn covers(&self, t: f64) -> bool {
        t >= self.t_start - EPS_S && t <= self.t_end + EPS_S
    }
}

/// The end of a word, by which the lines of the vertical picture are laid out: only what was known then counts, so that a word stays where it was
/// first shown.
#[derive(Clone, Debug)]
struct Ended {
    /// The stamp of its last letter.
    stamp_s: f64,
    /// The stream time when it was known.
    known_s: f64,
    /// The tones of the signals heard then, ascending, Hz.
    heard_hz: Box<[f64]>,
}

#[derive(Clone, Debug, Default)]
struct Station {
    items: VecDeque<Item>,
    revised: Vec<Revised>,
    /// The ends of its words, oldest first.
    ended: VecDeque<Ended>,
    rows: RowTracker,
    dots: DotMeter,
    stamp: Stamp,
    open: bool,
    /// Its tone now, Hz.
    tone_hz: Option<f64>,
    /// Its first word has no beginning ([`LetterLog::word_cut`]): the stamp of the last letter of it that is known.
    cut_start_s: Option<f64>,
    /// The stamps of letters of the other words that are cut (a hole in the sound, T44.43), oldest first.
    cuts: VecDeque<f64>,
}

/// The most stamps of cut words kept of a station.
const CUTS_KEPT: usize = 128;

/// The length of a dot of one station, measured on the distances between its letters (also for the film of a contact, `crate::replay`).
#[derive(Clone, Debug, Default)]
pub(crate) struct DotMeter {
    /// What the distances between the last letters say, newest last, seconds.
    dots_s: VecDeque<f64>,
}

impl DotMeter {
    /// The length of a dot, seconds. It comes from the distances between the letters themselves, so that it stands also while the
    /// program has no speed to show. (The shown speed was several times too high on a weak signal when this was written, `docs/results/func6-uklad-liter.md`;
    /// T67.33f repaired it.)
    pub(crate) fn dot_s(&self) -> f64 {
        let mut dots: Vec<f64> = self.dots_s.iter().copied().collect();
        dots.sort_by(f64::total_cmp);
        // the last letter of a word is stamped late, which makes a dot look longer: of two middle ones the shorter
        dots.get(dots.len().saturating_sub(1) / 2)
            .copied()
            .unwrap_or(dit_seconds(DEFAULT_WPM))
    }

    /// Nothing was measured yet.
    pub(crate) fn is_empty(&self) -> bool {
        self.dots_s.is_empty()
    }

    /// The letter `token` was read at `time_s` right after `prev` (its token and its stamp) of the same word: how long is a dot?
    /// `None` when the distance is not that of two letters.
    pub(crate) fn measure(
        &mut self,
        prev: (u8, f64),
        token: u8,
        time_s: f64,
        stamp: Stamp,
    ) -> Option<f64> {
        // from stamp to stamp there is a whole letter and a pause
        let letter = match stamp {
            Stamp::AfterEnd => token,
            Stamp::Start => prev.0,
        };
        let dot_s = (time_s - prev.1) / (length_dots(letter) + LETTER_GAP_DOTS);
        if !(DOT_LIMITS_S.0..=DOT_LIMITS_S.1).contains(&dot_s) {
            return None;
        }
        self.dots_s.push_back(dot_s);
        if self.dots_s.len() > SPEED_LETTERS {
            self.dots_s.pop_front();
        }
        Some(dot_s)
    }
}

/// How much earlier the last letter of a word was than its stamp says, seconds: known when the space after it comes.
pub(crate) fn late_s(letter_time_s: f64, space_time_s: f64, dot_s: f64) -> f64 {
    // the fewer dots after the letter the space comes, the later the letter was stamped
    let late_s = (SPACE_LAG_DOTS - STAMP_LAG_DOTS) * dot_s - (space_time_s - letter_time_s);
    late_s.clamp(0.0, LATE_LIMIT_DOTS * dot_s)
}

impl Station {
    fn dot_s(&self) -> f64 {
        self.dots.dot_s()
    }

    /// The letters and gaps to show: the raw reading or, with `revised`, the revisions in the place of what they cover.
    fn reading(&self, revised: bool) -> Vec<Item> {
        if !revised || self.revised.is_empty() {
            return self.items.iter().copied().collect();
        }
        // (time, order): a revision comes before a raw item of its instant, as in the text
        let mut groups: Vec<(f64, u8, &[Item])> = self
            .revised
            .iter()
            .map(|r| (r.t_start, 0, r.items.as_slice()))
            .collect();
        for it in &self.items {
            if !self.revised.iter().any(|r| r.covers(it.time_s())) {
                groups.push((it.time_s(), 1, std::slice::from_ref(it)));
            }
        }
        groups.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        groups
            .into_iter()
            .flat_map(|(_, _, g)| g.iter().copied())
            .collect()
    }
}

/// For every token of `ctx` the item of `raw` whose place it takes: the alignment with the fewest changes, in which a letter may stand
/// for another letter but not for a gap. `None` for a token the context added.
fn align(raw: &[Item], ctx: &[u8]) -> Vec<Option<usize>> {
    let (n, m) = (raw.len(), ctx.len());
    let pair = |i: usize, j: usize| match (&raw[i], ctx[j]) {
        (Item::Gap(_), SPACE) => Some(0u32),
        (Item::Gap(_), _) | (Item::Letter(_), SPACE) => None,
        (Item::Letter(l), t) => Some(u32::from(l.token != t)),
    };
    // cost[i][j]: the fewest changes that make ctx[j..] of raw[i..]
    let mut cost = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..=n).rev() {
        for j in (0..=m).rev() {
            cost[i][j] = match (i < n, j < m) {
                (false, false) => 0,
                (true, false) => cost[i + 1][j] + 1,
                (false, true) => cost[i][j + 1] + 1,
                (true, true) => {
                    let one = cost[i + 1][j].min(cost[i][j + 1]) + 1;
                    pair(i, j).map_or(one, |p| one.min(cost[i + 1][j + 1] + p))
                }
            };
        }
    }
    let mut out = vec![None; m];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if pair(i, j).is_some_and(|p| cost[i][j] == cost[i + 1][j + 1] + p) {
            out[j] = Some(i);
            i += 1;
            j += 1;
        } else if cost[i][j] == cost[i + 1][j] + 1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// The confidences of the revised tokens, as in the text: a letter the context left alone keeps its own, a changed one is certain.
fn confidences(raw: &[Item], ctx: &[u8]) -> Vec<f32> {
    let token = |it: &Item| match it {
        Item::Letter(l) => l.token,
        Item::Gap(_) => SPACE,
    };
    let tokens: Vec<u8> = raw.iter().map(token).collect();
    match_map(&tokens, ctx)
        .into_iter()
        .map(|m| match m.map(|i| raw[i]) {
            Some(Item::Letter(l)) => l.conf,
            _ => 1.0,
        })
        .collect()
}

/// The revised tokens as items with places: a token in the place of a raw letter keeps that letter's times, an added one stands
/// between its neighbours. `range` is the stretch of the revision, for a text that has no letter to hold on to. With `second` (the text
/// of the second opinion) every letter is certain.
fn place_revision(
    raw: &[Item],
    ctx: &[u8],
    range: (f64, f64),
    dot_s: f64,
    second: bool,
) -> Vec<Item> {
    let map = align(raw, ctx);
    // two decoders agree on every letter of a second opinion, also on one that it did not change
    let conf = if second {
        vec![1.0; ctx.len()]
    } else {
        confidences(raw, ctx)
    };
    let mut out: Vec<Option<Item>> = map
        .iter()
        .zip(ctx)
        .zip(&conf)
        .map(|((m, &token), &conf)| match m.map(|i| raw[i]) {
            Some(Item::Letter(l)) => Some(Item::Letter(Letter { token, conf, ..l })),
            Some(gap) => Some(gap),
            None if token == SPACE => Some(Item::Gap(range.0)),
            None => None,
        })
        .collect();
    let known = |it: &Option<Item>| match it {
        Some(Item::Letter(l)) => Some(*l),
        _ => None,
    };
    // the usual distance of two neighbouring letters, for a letter added at an end
    let step = 10.0 * dot_s;
    let mut left: Option<Letter> = None;
    let mut j = 0;
    while j < ctx.len() {
        if let Some(l) = known(&out[j]) {
            left = Some(l);
        }
        if out[j].is_some() {
            j += 1;
            continue;
        }
        // the letters added in a row, gaps between them included, and the known letter after them
        let end = (j..ctx.len())
            .find(|&k| known(&out[k]).is_some())
            .unwrap_or(ctx.len());
        let right = out.get(end).and_then(known);
        let added: Vec<usize> = (j..end).filter(|&k| out[k].is_none()).collect();
        let n = added.len() as f64;
        for (k, &at) in added.iter().enumerate() {
            let k = k as f64 + 1.0;
            let between = |a: f64, b: f64| a + (b - a) * k / (n + 1.0);
            let (time_s, at_s, freq_hz) = match (left, right) {
                (Some(a), Some(b)) => (
                    between(a.time_s, b.time_s),
                    between(a.at_s, b.at_s),
                    a.freq_hz,
                ),
                (Some(a), None) => (a.time_s + k * step, a.at_s + k * step, a.freq_hz),
                (None, Some(b)) => {
                    let back = (n + 1.0 - k) * step;
                    (b.time_s - back, b.at_s - back, b.freq_hz)
                }
                (None, None) => {
                    let t = between(range.0, range.1);
                    (t, t, 0.0)
                }
            };
            out[at] = Some(Item::Letter(Letter {
                token: ctx[at],
                time_s: time_s.clamp(range.0, range.1.max(range.0)),
                at_s,
                late_s: 0.0,
                conf: conf[at],
                freq_hz,
            }));
        }
        j = end;
    }
    // a gap of the raw text at the edge of the stretch stays: the decoder may stamp a space with the time of the next transmission
    let gap_at = |mut it: Box<dyn Iterator<Item = &Item> + '_>| match it.next() {
        Some(Item::Gap(t)) => Some(Item::Gap(*t)),
        _ => None,
    };
    let mut items: Vec<Item> = Vec::with_capacity(ctx.len() + 2);
    items.extend(gap_at(Box::new(raw.iter())));
    items.extend(out.into_iter().flatten());
    items.extend(gap_at(Box::new(raw.iter().rev())));
    items
}

/// The speed of the picture over time: where a moment lies, in columns.
#[derive(Clone, Debug)]
struct SpeedMap {
    /// `(from this time on, the column there, columns a second)`, oldest first; the first one also holds before its time.
    parts: Vec<(f64, f64, f64)>,
}

impl Default for SpeedMap {
    fn default() -> Self {
        SpeedMap {
            parts: vec![(0.0, 0.0, DEFAULT_SPEED)],
        }
    }
}

impl SpeedMap {
    fn column(&self, t: f64) -> f64 {
        let i = self.parts.partition_point(|p| p.0 <= t).saturating_sub(1);
        self.parts
            .get(i)
            .map_or(0.0, |&(from, at, per_s)| at + (t - from) * per_s)
    }

    fn time(&self, column: f64) -> f64 {
        let i = self
            .parts
            .partition_point(|p| p.1 <= column)
            .saturating_sub(1);
        self.parts
            .get(i)
            .map_or(0.0, |&(from, at, per_s)| from + (column - at) / per_s)
    }

    /// The picture has `per_s` columns a second from `from_s` on; true when that is a change.
    fn set(&mut self, from_s: f64, per_s: f64) -> bool {
        let same = self.parts.last().is_some_and(|p| p.2 == per_s);
        if same || !(from_s.is_finite() && per_s.is_finite() && per_s > 0.0) {
            return false;
        }
        let at = self.column(from_s);
        // a second change at the same moment takes the place of the first
        self.parts.retain(|p| p.0 < from_s);
        self.parts.push((from_s, at, per_s));
        true
    }

    fn forget_before(&mut self, t: f64) {
        let i = self.parts.partition_point(|p| p.0 <= t).saturating_sub(1);
        self.parts.drain(..i);
    }
}

/// The letters of all stations, as they were read.
#[derive(Clone, Debug, Default)]
pub struct LetterLog {
    stations: BTreeMap<u32, Station>,
    ends: WordEnds,
    speed: SpeedMap,
    /// The stretch of stream time of a stopped picture ([`LetterLog::hold`]).
    held: Option<(f64, f64)>,
    newest_s: f64,
    /// The tones of the signals heard now, read or not, Hz.
    heard_hz: Vec<f64>,
    /// When the dial of the radio was turned fast: a word of that time is no callsign.
    turns: TextTurns,
    /// Where the words of the vertical picture stand.
    board: lines::Board,
    /// Where they stand on the stopped picture (FUNC8.5), and the stretch of time it holds (the bits of its two ends).
    past: ([u64; 2], lines::Board),
    version: u64,
    line_version: u64,
}

impl LetterLog {
    /// An empty log.
    pub fn new() -> Self {
        Self::default()
    }

    /// Changes with everything that can change the layout: a picture whose log has the same version needs no new layout.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The same for [`LetterLog::lines`]: it does not change with every letter, only when a word ended or was corrected.
    pub fn line_version(&self) -> u64 {
        self.line_version
    }

    fn changed(&mut self) {
        self.version += 1;
        self.line_version += 1;
    }

    /// The picture is at the stream time `now_s`, and these are the tones of the signals heard on it, also of those that nobody reads: the words of
    /// the vertical picture end before the next trace. Call it with every row of the picture.
    pub fn on_heard(&mut self, now_s: f64, tones_hz: &[f64]) {
        self.newest_s = self.newest_s.max(now_s);
        self.heard_hz.clear();
        self.heard_hz.extend_from_slice(tones_hz);
    }

    /// The tones moved by `delta_hz` (the dial of the radio, a tuning from the program): the stations are heard there from now on. The letters stay
    /// where they were read.
    pub fn shift_tones(&mut self, delta_hz: f64) {
        if delta_hz.is_finite() {
            let tones = self
                .stations
                .values_mut()
                .filter_map(|s| s.tone_hz.as_mut());
            tones.for_each(|hz| *hz += delta_hz);
        }
    }

    /// The dial of the radio moved the tones by `delta_hz`, read at the stream time `at_s` ([`crate::turns`]): a word heard around a fast turn has the
    /// look of any other word, for it names nobody.
    pub fn note_turn(&mut self, delta_hz: f64, at_s: f64) {
        if self.turns.note(delta_hz, at_s) {
            self.changed();
        }
    }

    /// The word that is sent on `channel` is cut (`EngineEvent::WordCut`): it has no beginning (`start`, its letters are known up to the stamp
    /// `time_s`) or no end. It is no callsign, also after a revision: it has the look of any other word. Its place, and which words make room for which,
    /// stay as they were for its letters. The first word of a station is cut by the stamps up to `time_s` (T67.69), a later one by the stamp of one of
    /// its letters (T44.43), so a whole word that the decoder glued to it and a revision parts from it keeps its look.
    pub fn word_cut(&mut self, channel: u32, time_s: f64, start: bool) {
        let Some(st) = self.stations.get_mut(&channel).filter(|st| st.open) else {
            return;
        };
        let gap = |it: &Item| matches!(it, Item::Gap(_));
        let open_from = st.items.iter().rposition(gap).map_or(0, |i| i + 1);
        if start && st.items.iter().take(open_from).all(gap) {
            st.cut_start_s = Some(time_s);
        } else {
            // (without an end: the classic decoder stamps a letter with its beginning, the event carries its end)
            let letter = |it: &Item| match it {
                Item::Letter(l) => Some(l.time_s),
                Item::Gap(_) => None,
            };
            let last = || st.items.iter().rev().find_map(letter);
            let Some(stamp_s) = (if start { Some(time_s) } else { last() }) else {
                return;
            };
            st.cuts.push_back(stamp_s);
            if st.cuts.len() > CUTS_KEPT {
                st.cuts.pop_front();
            }
            if !start {
                // the vertical picture may have shown the word already
                self.line_version += 1;
            }
        }
        // (a beginning alone does not change `line_version`: the vertical picture shows a word when it has ended, and that comes after this)
        self.version += 1;
    }

    /// The look of a word of `channel` whose letters have these `stamps`: `kind`, but no callsign for a word that is cut.
    fn look(
        &self,
        channel: u32,
        mut stamps: impl Iterator<Item = f64>,
        kind: LetterKind,
    ) -> LetterKind {
        if kind != LetterKind::Call {
            return kind;
        }
        let Some(st) = self.stations.get(&channel) else {
            return kind;
        };
        let cut_at = |t: f64| st.cuts.iter().any(|c| (c - t).abs() <= EPS_S);
        let first = stamps.next();
        let from_cut_start = |t: f64| st.cut_start_s.is_some_and(|upto| t <= upto + EPS_S);
        match first.is_some_and(from_cut_start) || first.into_iter().chain(stamps).any(cut_at) {
            true => LetterKind::Plain,
            false => kind,
        }
    }

    /// The letters of `channel` up to now are whole words.
    fn word_ended(&mut self, channel: u32) {
        let last = self.stations.get(&channel).and_then(|st| {
            let stamp_s = st.items.iter().rev().find_map(|it| match it {
                Item::Letter(l) => Some(l.time_s),
                Item::Gap(_) => None,
            })?;
            let new = st.ended.back().is_none_or(|e| e.stamp_s < stamp_s);
            (new && stamp_s.is_finite()).then_some(stamp_s)
        });
        let Some(stamp_s) = last else {
            return;
        };
        let stations = self.stations.values().filter(|st| st.open);
        let mut heard_hz: Vec<f64> = stations.filter_map(|st| st.tone_hz).collect();
        heard_hz.extend(&self.heard_hz);
        heard_hz.sort_by(f64::total_cmp);
        if let Some(st) = self.stations.get_mut(&channel) {
            st.ended.push_back(Ended {
                stamp_s,
                known_s: self.newest_s.max(stamp_s),
                heard_hz: heard_hz.into(),
            });
            self.line_version += 1;
        }
    }

    /// A channel opened whose decoder stamps the letters so. The letters of a channel that was not announced here are not kept: RTTY has
    /// none on the picture.
    pub fn on_opened(&mut self, channel: u32, stamp: Stamp) {
        let st = self.stations.entry(channel).or_default();
        st.stamp = stamp;
        st.rows.set_stamp(Some(stamp));
        st.open = true;
    }

    /// A decoded character of `channel`, which was at `freq_hz` when it was read.
    pub fn on_char(&mut self, channel: u32, ch: &DecodedChar, freq_hz: f64) {
        let Some(st) = self.stations.get_mut(&channel).filter(|st| st.open) else {
            return;
        };
        self.version += 1;
        if ch.token == SPACE {
            st.rows.on_char(ch);
            let dot_s = st.dot_s();
            if let (Stamp::AfterEnd, Some(Item::Letter(l))) = (st.stamp, st.items.back_mut()) {
                l.late_s = late_s(l.time_s, ch.time_s, dot_s);
            }
            st.items.push_back(Item::Gap(ch.time_s));
            self.ends.push(channel, ch);
            self.word_ended(channel);
            return;
        }
        st.tone_hz = Some(freq_hz);
        // a pause that begins a paragraph of the text ends the word, also without a space
        let last_s = st.items.back().map(Item::time_s);
        if st.rows.on_char(ch) {
            if let Some(t) = last_s {
                st.items.push_back(Item::Gap((t + ch.time_s) / 2.0));
            }
            self.ends.end_word(channel);
            self.word_ended(channel);
        }
        let Some(st) = self.stations.get_mut(&channel) else {
            return;
        };
        if let Some(Item::Letter(prev)) = st.items.back() {
            st.dots
                .measure((prev.token, prev.time_s), ch.token, ch.time_s, st.stamp);
        }
        st.items.push_back(Item::Letter(Letter {
            token: ch.token,
            time_s: ch.time_s,
            at_s: middle_s(ch.token, ch.time_s, st.dot_s(), st.stamp),
            late_s: 0.0,
            conf: ch.confidence,
            freq_hz,
        }));
        self.ends.push(channel, ch);
        self.forget_old(ch.time_s);
    }

    /// The open channels at `now_s`, each with its tone and the seconds since its last key-down where they are known: the clock and the silence end
    /// a word that no space follows, as in the text.
    pub fn on_status(
        &mut self,
        now_s: f64,
        channels: impl IntoIterator<Item = (u32, f64, Option<f64>)>,
    ) {
        for (id, tone_hz, silence_s) in channels {
            if let Some(st) = self.stations.get_mut(&id).filter(|st| st.open) {
                st.tone_hz = Some(tone_hz);
                self.ends.set_key_silence(id, silence_s);
            }
        }
        self.forget_old(now_s);
        for channel in self.ends.tick(now_s) {
            self.version += 1;
            self.word_ended(channel);
        }
    }

    /// The channel closed: its last word is finished.
    pub fn on_closed(&mut self, channel: u32) {
        self.ends.forget(channel);
        self.word_ended(channel);
        if let Some(st) = self.stations.get_mut(&channel) {
            st.rows.reset();
            st.dots = DotMeter::default();
            st.open = false;
            self.version += 1;
        }
    }

    /// The context revised the text of `channel` between two stamps: `tokens` take the place of the letters read there. With `second`
    /// they are the text of the second opinion: every letter of it is certain (confidence 1), and empty `tokens` take the letters away.
    pub fn on_revision(
        &mut self,
        channel: u32,
        t_start: f64,
        t_end: f64,
        tokens: &[u8],
        second: bool,
    ) {
        let Some(st) = self.stations.get_mut(&channel) else {
            return;
        };
        if !(t_start.is_finite() && t_end.is_finite()) {
            return;
        }
        let raw: Vec<Item> = st
            .items
            .iter()
            .filter(|it| it.time_s() >= t_start - EPS_S && it.time_s() <= t_end + EPS_S)
            .copied()
            .collect();
        let mut items = place_revision(&raw, tokens, (t_start, t_end), st.dot_s(), second);
        // nothing is left of the letters: what was sent before and after them are two words, as in the text
        let letter = |it: &Item| matches!(it, Item::Letter(_));
        if raw.iter().any(letter) && !items.iter().any(letter) {
            items.push(Item::Gap(t_start));
        }
        // a text without a letter to hold on to takes the tone of the station's last letter
        let near = st.items.iter().rev().find_map(|it| match it {
            Item::Letter(l) => Some(l.freq_hz),
            Item::Gap(_) => None,
        });
        for it in &mut items {
            if let (Item::Letter(l), Some(f)) = (it, near) {
                if l.freq_hz == 0.0 {
                    l.freq_hz = f;
                }
            }
        }
        st.revised.push(Revised {
            t_start,
            t_end,
            items,
        });
        self.changed();
    }

    /// The picture has `columns_per_s` columns a second from the stream time `from_s` on (cheap when that is no change: call it with every
    /// row of the picture).
    pub fn set_picture_speed(&mut self, from_s: f64, columns_per_s: f64) {
        if self.speed.set(from_s, columns_per_s) {
            self.changed();
        }
    }

    /// The stream time at the left edge of a picture of `columns` columns whose right edge is at `now_s`.
    pub fn left_edge_s(&self, now_s: f64, columns: usize) -> f64 {
        self.speed.time(self.speed.column(now_s) - columns as f64)
    }

    /// Forgets everything but the speed of the picture (a new recording, a new session): the time starts again, the channels open again.
    pub fn clear(&mut self) {
        let per_s = self.speed.parts.last().map_or(DEFAULT_SPEED, |p| p.2);
        *self = LetterLog {
            speed: SpeedMap {
                parts: vec![(0.0, 0.0, per_s)],
            },
            version: self.version + 1,
            line_version: self.line_version + 1,
            ..Self::default()
        };
    }

    /// Keeps what was said from `range.0` to `range.1` (stream seconds) however old it gets: the words of a stopped picture (FUNC8.5).
    /// `None` gives it up again.
    pub fn hold(&mut self, range: Option<(f64, f64)>) {
        self.held = range;
    }

    fn forget_old(&mut self, now_s: f64) {
        self.newest_s = self.newest_s.max(now_s);
        let limit = self.newest_s - KEEP_S;
        let held = self.held;
        let keep = |t: f64| t >= limit || held.is_some_and(|(a, b)| (a..=b).contains(&t));
        self.stations.retain(|_, st| {
            st.items.retain(|it| keep(it.time_s()));
            st.revised.retain(|r| keep(r.t_end));
            st.cuts.retain(|t| keep(*t));
            st.ended.retain(|e| keep(e.stamp_s));
            st.open || !st.items.is_empty()
        });
        self.speed
            .forget_before(held.map_or(limit, |(a, _)| limit.min(a)));
    }

    /// The words on the picture `view` whose left edge is at the stream time `from_s`, by station and time. `highlights` are the marks
    /// of the alarms ([`crate::alert::AlertCenter::highlights`]): a word under an exact one is the operator's own callsign.
    pub fn layout(
        &self,
        view: &LetterView,
        highlights: &[Highlight],
        from_s: f64,
    ) -> Vec<PictureWord> {
        self.layout_until(view, highlights, from_s, f64::INFINITY)
    }

    /// As [`LetterLog::layout`], for a stopped picture that ends at the stream time `to_s` (FUNC8.5): a word that begins after it is not there.
    pub fn layout_until(
        &self,
        view: &LetterView,
        highlights: &[Highlight],
        from_s: f64,
        to_s: f64,
    ) -> Vec<PictureWord> {
        if !(view.letter_cols.is_finite() && view.letter_cols > 0.0) {
            return Vec::new();
        }
        let left = self.speed.column(from_s);
        let old = self.speed.column(from_s - EDGE_S);
        let mut found: Vec<Candidate> = Vec::new();
        for (&channel, st) in &self.stations {
            let own = own_calls(highlights, channel);
            let words = words_of(
                &st.reading(view.revised),
                self.ends.is_open(channel),
                &own,
                &self.turns,
            );
            let mut line = Line::new(view.letter_cols);
            for (i, w) in words.iter().enumerate() {
                let letters: Vec<Want> = w
                    .letters
                    .iter()
                    .map(|l| Want {
                        x: self.speed.column(l.at_s),
                        signal: self.speed.column(l.at_s - l.late_s),
                        width: l.text(view.unreadable_below).chars().count() as f64,
                    })
                    .collect();
                line.add(i, &letters, w.kind, w.done);
            }
            let front = view.front.contains(&channel);
            for put in line.put.chunk_by(|a, b| a.word == b.word) {
                let word = &words[put[0].word];
                let (first, last) = (put[0], put[put.len() - 1]);
                let half = view.letter_cols / 2.0;
                let x = (first.x - first.width * half, last.x + last.width * half);
                let at_s = word.letters[0].at_s;
                if at_s > to_s {
                    continue;
                }
                let at = self.speed.column(at_s);
                let hz = word.letters[0].freq_hz;
                let Some(y) = view.height_of(hz) else {
                    continue;
                };
                if x.1 < old {
                    continue;
                }
                found.push(Candidate {
                    rank: rank(word.kind, front),
                    x,
                    word: PictureWord {
                        channel,
                        kind: self.look(channel, word.letters.iter().map(|l| l.time_s), word.kind),
                        hz,
                        y,
                        at_s,
                        letters: put
                            .iter()
                            .zip(&word.letters)
                            .map(|(p, l)| PictureLetter {
                                ahead: p.x - at,
                                text: l.text(view.unreadable_below),
                                uncertain: l.conf < view.uncertain_below
                                    || l.unread(view.unreadable_below),
                            })
                            .collect(),
                    },
                });
            }
        }
        // between stations the more important word stays; of two equal ones that of the station that appeared first, always the same
        // one, so that pieces of two texts do not alternate
        found.sort_by(|a, b| {
            b.rank
                .cmp(&a.rank)
                .then(a.word.channel.cmp(&b.word.channel))
                .then(a.x.0.total_cmp(&b.x.0))
        });
        let gap = STATION_GAP * view.letter_cols;
        let mut kept: Vec<Candidate> = Vec::new();
        for c in found {
            let clash = kept.iter().any(|k| {
                k.word.channel != c.word.channel
                    && (k.word.y - c.word.y).abs() < view.row_h
                    && k.x.0 < c.x.1 + gap
                    && c.x.0 < k.x.1 + gap
            });
            if !clash {
                kept.push(c);
            }
        }
        kept.retain(|k| k.x.1 >= left);
        kept.sort_by(|a, b| {
            a.word
                .channel
                .cmp(&b.word.channel)
                .then(a.x.0.total_cmp(&b.x.0))
        });
        kept.into_iter().map(|k| k.word).collect()
    }
}

/// Which word stays where there is no room for two: the own callsign before the words of the chosen station and of the DX (`front`), those before other
/// callsigns, and these before the rest.
fn rank(kind: LetterKind, front: bool) -> u8 {
    match kind {
        LetterKind::Own => 3,
        _ if front => 2,
        LetterKind::Call => 1,
        LetterKind::Plain => 0,
    }
}

/// The stamps between which the alarm heard the own callsign on `channel`.
fn own_calls(highlights: &[Highlight], channel: u32) -> Vec<(f64, f64)> {
    highlights
        .iter()
        .filter(|h| h.channel == channel && h.kind == OwnCallKind::Exact)
        .map(|h| (h.t_start - EPS_S, h.t_end + EPS_S))
        .collect()
}

struct Candidate {
    rank: u8,
    /// From its left to its right end, columns.
    x: (f64, f64),
    word: PictureWord,
}

/// What the letters of a word are, which decides their colour and which of them stay when there is no room.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LetterKind {
    /// Any word, and every word that is not finished.
    Plain,
    /// A finished word that is a callsign.
    Call,
    /// The operator's own callsign, as the alarm marked it.
    Own,
}

/// The picture for which [`LetterLog::layout`] works, and the choices of the operator that matter to it. Lengths across the picture are
/// in its columns, lengths down it in points.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct LetterView {
    /// The width of one letter, columns.
    pub letter_cols: f64,
    /// The height of the picture, points.
    pub height: f64,
    /// The tone at its top edge, Hz.
    pub lo_hz: f64,
    /// The tone at its bottom edge, Hz.
    pub hi_hz: f64,
    /// The height of a letter, points: at the top and the bottom edge the letters stay whole.
    pub letter_h: f64,
    /// Two stations closer than this do not both show their letters, points.
    pub row_h: f64,
    /// A letter with a confidence below this is marked as uncertain.
    pub uncertain_below: f32,
    /// A letter with a confidence below this is a `?`; `None`: never.
    pub unreadable_below: Option<f32>,
    /// Shows the reading as the context revised it (as the text does).
    pub revised: bool,
    /// The stations whose words go before those of others: the chosen one, the DX.
    pub front: Vec<u32>,
}

impl LetterView {
    /// The height of the letters of a station at `freq_hz`: the middle of them, points from the top. They lie on its trace. `None` when the
    /// picture does not show the tone.
    fn height_of(&self, freq_hz: f64) -> Option<f64> {
        let y = (freq_hz - self.lo_hz) / (self.hi_hz - self.lo_hz) * self.height;
        let half = self.letter_h / 2.0;
        (0.0..=self.height)
            .contains(&y)
            .then(|| y.min(self.height - half).max(half))
    }
}

/// A word on the picture.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PictureWord {
    /// Its station.
    pub channel: u32,
    /// What it is.
    pub kind: LetterKind,
    /// The tone of its station when it was read, Hz: a click on the word means this tone.
    pub hz: f64,
    /// The middle of its letters, points from the top of the picture.
    pub y: f64,
    /// The stream time of the signal of its first letter, from which its letters are placed (find its column with
    /// [`ColumnTimes::x_of`]). It does not change while the word grows, so a new letter does not make the others tremble: the columns of a
    /// picture are not equally long.
    pub at_s: f64,
    /// The letters, first to last.
    pub letters: Vec<PictureLetter>,
}

/// A letter of a [`PictureWord`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PictureLetter {
    /// How far its middle stands to the right of the place of [`PictureWord::at_s`], columns (the first letter of a word may stand a
    /// little to its left).
    pub ahead: f64,
    /// The letter; a prosign is one letter (`<SK>`). A `?` was sent, or it stands for a letter that could not be read, which is `uncertain`.
    pub text: &'static str,
    /// The decoder is not sure of it.
    pub uncertain: bool,
}

struct Word {
    letters: Vec<Letter>,
    kind: LetterKind,
    done: bool,
}

/// The words of a reading; the last one is not finished while `open`. `own`: the stamps between which the own callsign was heard.
/// A word of a fast turn (`turns`) is no callsign.
fn words_of(items: &[Item], open: bool, own: &[(f64, f64)], turns: &FastTurns) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut letters: Vec<Letter> = Vec::new();
    let mut close = |letters: &mut Vec<Letter>, done: bool| {
        if letters.is_empty() {
            return;
        }
        let letters = std::mem::take(letters);
        let mine = letters
            .iter()
            .any(|l| own.iter().any(|o| l.time_s >= o.0 && l.time_s <= o.1));
        let kind = if mine {
            LetterKind::Own
        } else if done && is_call(&letters) && !is_turned(&letters, turns) {
            LetterKind::Call
        } else {
            LetterKind::Plain
        };
        out.push(Word {
            letters,
            kind,
            done,
        });
    };
    for it in items {
        match it {
            Item::Letter(l) => letters.push(*l),
            Item::Gap(_) => close(&mut letters, true),
        }
    }
    close(&mut letters, !open);
    out
}

/// Whether a part of the word was heard while the dial was turned fast.
fn is_turned(letters: &[Letter], turns: &FastTurns) -> bool {
    let ends = letters.first().zip(letters.last());
    ends.is_some_and(|(a, b)| turns.hides(a.time_s, b.time_s))
}

/// Whether a finished word is a callsign, by the rule of the text.
fn is_call(letters: &[Letter]) -> bool {
    let text = |l: &Letter| token_str(l.token).unwrap_or("?");
    let raw: String = letters.iter().map(text).collect();
    let masked = mask_low_confidence(letters.iter().map(|l| (text(l), l.conf)), CALL_MIN_CONF);
    classify_masked(&raw, &masked) == WordKind::Call
}

/// A letter that asks for a place on the line of its station, columns.
#[derive(Clone, Copy, Debug)]
struct Want {
    /// The middle of its signal as it was known when the letter was read.
    x: f64,
    /// The same as it is known now: farther to the left once the space after the letter came.
    signal: f64,
    /// Its width in letters (a prosign is wider).
    width: f64,
}

/// A letter on the line of its station.
#[derive(Clone, Copy, Debug)]
struct Put {
    /// Where it is and where it was when it was first shown, columns.
    x: f64,
    first_x: f64,
    width: f64,
    word: usize,
    kind: LetterKind,
}

/// The letters of one station, side by side.
struct Line {
    put: Vec<Put>,
    /// The width of a letter, columns.
    w: f64,
}

impl Line {
    fn new(w: f64) -> Self {
        Line { put: Vec::new(), w }
    }

    /// The least distance between the middles of `prev` and of a letter of `word` after it.
    fn step(&self, prev: &Put, width: f64, word: usize) -> f64 {
        let gap = if prev.word == word { 0.0 } else { WORD_GAP };
        ((prev.width + width) / 2.0 + gap) * self.w
    }

    /// The letters of the next word: shows it, or not.
    fn add(&mut self, word: usize, letters: &[Want], kind: LetterKind, done: bool) {
        let start = self.put.len();
        for (k, l) in letters.iter().enumerate() {
            let mut x = l.x;
            if let Some(prev) = self.put.last().copied() {
                let over = prev.x + self.step(&prev, l.width, word) - l.x;
                if over > 0.0 {
                    let moved = if k == 0 && over > START_LIMIT * self.w {
                        f64::INFINITY
                    } else {
                        over - self.give_way(SHARE_LEFT * over)
                    };
                    if moved > LIMIT * self.w {
                        self.put.truncate(start);
                        if done && kind > LetterKind::Plain {
                            self.take_place(word, letters, kind);
                        }
                        return;
                    }
                    x = l.x + moved;
                }
            }
            self.put.push(Put {
                x,
                first_x: x,
                width: l.width,
                word,
                kind,
            });
            if l.signal < l.x {
                self.move_back(l.signal);
            }
        }
    }

    /// The space after the last letter came and told where its signal is: the letter goes to the left up to `to`, as far as the one before
    /// it and [`MAX_SHIFT`] let it.
    fn move_back(&mut self, to: f64) {
        let Some((last, before)) = self.put.split_last() else {
            return;
        };
        let beside = before.last().map_or(f64::NEG_INFINITY, |prev| {
            prev.x + self.step(prev, last.width, last.word)
        });
        let x = to.max(beside).max(last.first_x - MAX_SHIFT * self.w);
        if let Some(last) = self.put.last_mut() {
            last.x = last.x.min(x);
        }
    }

    /// Moves the end of the line to the left by up to `by` columns and returns by how much. No letter goes further than [`MAX_SHIFT`]
    /// from where it was first shown, and a free space is used up before the letter on its left moves.
    fn give_way(&mut self, by: f64) -> f64 {
        let mut room = by;
        let mut free = 0.0;
        for i in (0..self.put.len()).rev() {
            let p = self.put[i];
            room = room.min(free + p.x - (p.first_x - MAX_SHIFT * self.w));
            if i == 0 || room <= free {
                break;
            }
            let prev = self.put[i - 1];
            free += p.x - prev.x - self.step(&prev, p.width, p.word);
        }
        let room = room.max(0.0);
        let mut d = room;
        for i in (0..self.put.len()).rev() {
            if d <= 0.0 {
                break;
            }
            self.put[i].x -= d;
            if i > 0 {
                let (prev, p) = (self.put[i - 1], self.put[i]);
                d = prev.x + self.step(&prev, p.width, p.word) - p.x;
            }
        }
        room
    }

    /// A finished callsign that did not fit: spread evenly around its signal, in the place of the less important words before it. Beside
    /// an equal one only when that is not too far.
    fn take_place(&mut self, word: usize, letters: &[Want], kind: LetterKind) {
        let signals: Vec<(f64, f64)> = letters.iter().map(|l| (l.signal, l.width)).collect();
        let mut xs = spread(&signals, self.w);
        let mut keep = self.put.len();
        while keep > 0 {
            let prev = self.put[keep - 1];
            let over = prev.x + self.step(&prev, letters[0].width, word) - xs[0];
            if over <= 0.0 {
                break;
            }
            if prev.kind >= kind {
                let far = xs
                    .iter()
                    .zip(letters)
                    .map(|(x, l)| x + over - l.signal)
                    .fold(0.0, f64::max);
                if far > LIMIT * self.w {
                    return;
                }
                xs.iter_mut().for_each(|x| *x += over);
                break;
            }
            keep = self.put[..keep].partition_point(|p| p.word < prev.word);
        }
        self.put.truncate(keep);
        self.put.extend(xs.iter().zip(letters).map(|(&x, l)| Put {
            x,
            first_x: x,
            width: l.width,
            word,
            kind,
        }));
    }
}

/// The places of the letters of one word, `(place, width)`, side by side and together as close to their places as they can be (least
/// squares).
fn spread(letters: &[(f64, f64)], w: f64) -> Vec<f64> {
    // with the least distances taken out the places only have to rise: neighbours that do not are pooled at their mean
    let mut offsets = Vec::with_capacity(letters.len());
    let mut pools: Vec<(f64, usize)> = Vec::new();
    let mut off = 0.0;
    for (i, l) in letters.iter().enumerate() {
        if i > 0 {
            off += (letters[i - 1].1 + l.1) / 2.0 * w;
        }
        offsets.push(off);
        let mut pool = (l.0 - off, 1);
        while let Some(&(sum, n)) = pools.last() {
            if sum / n as f64 <= pool.0 / pool.1 as f64 {
                break;
            }
            pools.pop();
            pool = (pool.0 + sum, pool.1 + n);
        }
        pools.push(pool);
    }
    pools
        .iter()
        .flat_map(|&(sum, n)| std::iter::repeat_n(sum / n as f64, n))
        .zip(offsets)
        .map(|(base, off)| base + off)
        .collect()
}

/// When each column of the picture began, stream seconds: the place of a moment on the picture. It remembers as many columns again that
/// have left the picture, because a word whose first letter is gone still shows the others.
#[derive(Clone, Debug)]
pub struct ColumnTimes {
    columns: usize,
    starts: VecDeque<f64>,
}

impl ColumnTimes {
    /// A picture of `columns` columns with nothing on it.
    pub fn new(columns: usize) -> Self {
        ColumnTimes {
            columns,
            starts: VecDeque::with_capacity(2 * columns),
        }
    }

    /// A new column at the right edge, which began at `start_s`.
    pub fn push(&mut self, start_s: f64) {
        if self.starts.len() >= 2 * self.columns {
            self.starts.pop_front();
        }
        self.starts.push_back(start_s);
    }

    /// The columns stay on the picture but belong to no stream time any more (a new session).
    pub fn forget(&mut self) {
        self.starts.clear();
    }

    /// The stream time at which the oldest column on the picture began: the left edge for [`LetterLog::layout`]. `None` without columns.
    pub fn first_s(&self) -> Option<f64> {
        let left = self.starts.len().saturating_sub(self.columns);
        self.starts.get(left).copied()
    }

    /// The place of the stream time `t_s`, in columns from the left edge of the picture: negative when it has left the picture, up to the
    /// number of columns at the right edge. `column_s`: the length of the newest column, seconds. `None` for a moment before the oldest
    /// column remembered.
    pub fn x_of(&self, t_s: f64, column_s: f64) -> Option<f64> {
        let i = self.starts.partition_point(|&s| s <= t_s).checked_sub(1)?;
        let start = self.starts[i];
        let length = self.starts.get(i + 1).map_or(column_s, |next| next - start);
        let inside = if length > 0.0 {
            (t_s - start) / length
        } else {
            0.0
        };
        Some((self.columns + i) as f64 - self.starts.len() as f64 + inside)
    }
}

#[cfg(test)]
mod tests;
