//! The words of the vertical picture (FUNC6.4): which words stand there, and where. Time runs down that picture at 4 to 9 points a second, too
//! slowly for letters on their traces, so a station writes whole words in lines beside its trace.
//!
//! A word stands at the height of the middle of its signal and moves down with it. It is shown when it has ended, by the rule of the text, and gets
//! its place with what was known then ([`super::Ended`]). Where it has no height of its own it follows on the line before it; with no room there it
//! takes the place of less important words of its station, waits for a line of its own, or is left out. A line ends before the trace of the next
//! signal, also of one that nobody reads.
//!
//! A word keeps the line it got ([`Board`]): no later signal, no other choice of a station and no correction of another word moves it. The rules and
//! the thresholds were written down before the code (`docs/QUESTIONS.md`, "2026-12-23 — FUNC6.4").

use super::{
    own_calls, rank, words_of, Ended, Item, Letter, LetterKind, LetterLog, SpeedMap, Station, EPS_S,
};
use crate::alert::Highlight;
use crate::turns::FastTurns;
use serde::{Deserialize, Serialize};

/// The height of a line of words, points.
pub const LINE_H: f64 = 14.0;
/// The middle of a line is never closer to the top edge than this, points: a word that ended before its signal went so far waits there for it.
pub const LINE_TOP: f64 = LINE_H / 2.0;
/// A line stands at most this far above the signal of its first word, points.
const AHEAD_LIMIT: f64 = 2.0 * LINE_H;
/// A station with room for fewer letters than this shows no words.
const ROOM_LETTERS: f64 = 6.0;
/// Half of a trace, Hz, but at least so many points: the words begin beside it.
const TRACE_HZ: f64 = 17.0;
const TRACE_W: f64 = 7.0;
/// A signal closer to a station than this is the station itself, Hz.
const SAME_HZ: f64 = 20.0;
/// The words end this far from the left and the right edge of the picture, points.
const EDGE_W: f64 = 2.0;

/// The vertical picture for which [`LetterLog::lines`] works, and the choices of the operator that matter to it. Lengths are in points.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct LineView {
    /// The width of one letter.
    pub letter_w: f64,
    /// The width of the picture.
    pub width: f64,
    /// The tone at its left edge, Hz.
    pub lo_hz: f64,
    /// The tone at its right edge, Hz.
    pub hi_hz: f64,
    /// The height of one of its rows.
    pub row_h: f64,
    /// A letter with a confidence below this is marked as uncertain.
    pub uncertain_below: f32,
    /// A letter with a confidence below this is a `?`; `None`: never.
    pub unreadable_below: Option<f32>,
    /// Shows the reading as the context revised it (as the text does).
    pub revised: bool,
    /// The stations whose words go before other words: the chosen one, the DX.
    pub front: Vec<u32>,
}

/// A line of words beside the trace of a station.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PictureLine {
    /// Its station.
    pub channel: u32,
    /// The left edge of its first letter, points from the left edge of the picture.
    pub x: f64,
    /// The stream time of the middle of its first word: the line moves down with the row of this time.
    pub at_s: f64,
    /// It stands so many rows above that row.
    pub ahead: f64,
    /// Its words, first to last, one letter apart.
    pub words: Vec<LineWord>,
}

impl PictureLine {
    /// Its width in letters, with those between the words.
    pub fn letters(&self) -> usize {
        let words: usize = self.words.iter().map(LineWord::letters).sum();
        words + self.words.len().saturating_sub(1)
    }
}

/// A word of a [`PictureLine`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LineWord {
    /// What it is.
    pub kind: LetterKind,
    /// The tone of its station when it was read, Hz: a click on the word means this tone.
    pub hz: f64,
    /// The letters, first to last, side by side.
    pub letters: Vec<LineLetter>,
}

impl LineWord {
    /// Its width in letters: a prosign (`<SK>`) is wider than one.
    pub fn letters(&self) -> usize {
        self.letters.iter().map(|l| l.text.chars().count()).sum()
    }

    /// Whether `other` is the same word: the same letters, and as important.
    fn reads_as(&self, other: &LineWord) -> bool {
        let texts =
            |w: &LineWord| -> Vec<&'static str> { w.letters.iter().map(|l| l.text).collect() };
        self.kind == other.kind && texts(self) == texts(other)
    }
}

/// A letter of a [`LineWord`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LineLetter {
    /// The letter, or a `?` in the place of one that could not be read.
    pub text: &'static str,
    /// The decoder is not sure of it.
    pub uncertain: bool,
}

/// The room for the words of a station beside its trace, points.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Room {
    from: f64,
    to: f64,
    /// On the left of the trace, where the words end beside it: there was no room between the trace and the right edge of the picture.
    left: bool,
}

impl LineView {
    fn is_sane(&self) -> bool {
        [
            self.letter_w,
            self.width,
            self.row_h,
            self.hi_hz - self.lo_hz,
        ]
        .iter()
        .all(|v| v.is_finite() && *v > 0.0)
    }

    fn x_of(&self, hz: f64) -> f64 {
        (hz - self.lo_hz) / (self.hi_hz - self.lo_hz) * self.width
    }

    /// From the middle of a trace to the words beside it.
    fn beside(&self) -> f64 {
        (self.x_of(self.lo_hz + TRACE_HZ)).max(TRACE_W)
    }

    /// The next signal of `heard` (ascending) on the picture to the right or to the left of the one at `hz`.
    fn next(&self, hz: f64, heard: &[f64], right: bool) -> Option<f64> {
        let on = |t: &f64| (self.lo_hz..=self.hi_hz).contains(t);
        let mut heard = heard.iter().copied().filter(on);
        if right {
            heard.find(|t| *t >= hz + SAME_HZ)
        } else {
            heard.rfind(|t| *t <= hz - SAME_HZ)
        }
    }

    /// A station at `hz` writes to the left of its trace: it is the last one, and the right edge of the picture is too close.
    fn turns(&self, hz: f64, heard: &[f64]) -> bool {
        let room = self.width - EDGE_W - (self.x_of(hz) + self.beside());
        self.next(hz, heard, true).is_none() && room < ROOM_LETTERS * self.letter_w
    }

    /// The part of the gap between the signals at `left` and `right` that each of the two gets when both write into it; `None` when that is too
    /// little for words: then all of it belongs to the left one.
    fn half(&self, left: f64, right: f64) -> Option<f64> {
        let gap = self.x_of(right) - self.x_of(left) - 2.0 * self.beside();
        let half = (gap - self.letter_w) / 2.0;
        (half >= ROOM_LETTERS * self.letter_w).then_some(half)
    }

    /// The room of a station at `hz` while these signals are `heard`; `None`: it shows no words.
    fn room(&self, hz: f64, heard: &[f64]) -> Option<Room> {
        if !(self.lo_hz..=self.hi_hz).contains(&hz) {
            return None;
        }
        let (x, beside) = (self.x_of(hz), self.beside());
        let room = if self.turns(hz, heard) {
            let to = x - beside;
            let from = match self.next(hz, heard, false) {
                Some(other) => to - self.half(other, hz)?,
                None => EDGE_W,
            };
            Room {
                from,
                to,
                left: true,
            }
        } else {
            let from = x + beside;
            let to = match self.next(hz, heard, true) {
                Some(other) => match self.half(hz, other).filter(|_| self.turns(other, heard)) {
                    Some(half) => from + half,
                    None => self.x_of(other) - beside,
                },
                None => self.width - EDGE_W,
            };
            Room {
                from,
                to,
                left: false,
            }
        };
        (room.to - room.from >= ROOM_LETTERS * self.letter_w).then_some(room)
    }
}

/// A word that has ended, as it reads now.
struct Told<'a> {
    channel: u32,
    word: LineWord,
    /// The stamps of its first and its last letter.
    span: (f64, f64),
    /// The stamps of all of its letters.
    stamps: Box<[f64]>,
    /// The middle of its signal.
    at_s: f64,
    /// What was known when it ended.
    ended: &'a Ended,
}

/// A word on the [`Board`].
#[derive(Clone, Debug)]
struct Put {
    word: LineWord,
    /// The stamps of its first and its last letter.
    span: (f64, f64),
    /// The stamps of all of its letters.
    stamps: Box<[f64]>,
}

/// A line on the [`Board`].
#[derive(Clone, Debug)]
struct Row {
    channel: u32,
    /// Its place, columns.
    column: f64,
    /// The middle of the signal of the word that began it.
    at_s: f64,
    /// The room that its words may take: as it was when the last one came.
    room: Room,
    words: Vec<Put>,
}

impl Row {
    /// How important it is, with its station among those in front or not.
    fn rank(&self, front: bool) -> u8 {
        let ranks = self.words.iter().map(|p| rank(p.word.kind, front));
        ranks.max().unwrap_or(0)
    }

    /// Its width, points: the words one letter apart.
    fn width(&self, letter_w: f64) -> f64 {
        let words: usize = self.words.iter().map(|p| p.word.letters()).sum();
        (words + self.words.len().saturating_sub(1)) as f64 * letter_w
    }

    fn fits(&self, letter_w: f64) -> bool {
        self.width(letter_w) <= self.room.to - self.room.from
    }

    /// Its left and its right edge.
    fn across(&self, letter_w: f64) -> (f64, f64) {
        let width = self.width(letter_w);
        if self.room.left {
            (self.room.to - width, self.room.to)
        } else {
            (self.room.from, self.room.from + width)
        }
    }

    /// Whether the two would stand over each other in lines of one height.
    fn overlaps(&self, other: &Row, letter_w: f64) -> bool {
        let (a, b) = (self.across(letter_w), other.across(letter_w));
        a.0 < b.1 && b.0 < a.1
    }

    /// The line with the word of `next` at its end; `None` when that word does not belong there, or has no room.
    fn with(&self, next: &Row, letter_w: f64) -> Option<Row> {
        let (first, last) = (self.words.first()?, self.words.last()?);
        let word = next.words.first()?;
        let same = self.room.left == next.room.left
            && (first.word.hz - word.word.hz).abs() < SAME_HZ
            && last.span.1 <= word.span.0 + EPS_S;
        if !same {
            return None;
        }
        let mut row = self.clone();
        if row.room.left {
            row.room.from = next.room.from;
        } else {
            row.room.to = next.room.to;
        }
        row.words.push(word.clone());
        row.fits(letter_w).then_some(row)
    }
}

/// A place for a new word.
struct Found {
    /// The line in which it stands.
    row: Row,
    /// The number of the line that got longer by it; `None`: it begins one.
    longer: Option<usize>,
    /// The numbers of the less important lines of its station whose place it takes.
    gone: Vec<usize>,
}

/// The lines of one picture as they stand, in the order in which they were begun. A word keeps the line it got; only another picture (its size, its
/// tones) gets new lines.
#[derive(Clone, Debug, Default)]
pub(super) struct Board {
    /// The picture, without the stations in front: they matter to the words that come, not to those that stand.
    view: Option<LineView>,
    rows: Vec<Row>,
    /// The words that found no place, with their stations.
    out: Vec<(u32, Put)>,
}

impl Board {
    fn turn_to(&mut self, view: &LineView) {
        let view = LineView {
            front: Vec::new(),
            ..view.clone()
        };
        if self.view.as_ref() != Some(&view) {
            *self = Board {
                view: Some(view),
                ..Board::default()
            };
        }
    }

    /// Gives the words on the board their present reading: `told`, by station and time. Gives back those that are new, or read otherwise than when
    /// they found no place.
    fn keep<'a>(&mut self, told: Vec<Told<'a>>, letter_w: f64) -> Vec<Told<'a>> {
        // the words as they were, by station and time, each with the number of its line
        let mut old: Vec<(u32, Option<usize>, Put)> = Vec::new();
        old.extend(self.out.drain(..).map(|(id, put)| (id, None, put)));
        for (i, row) in self.rows.iter_mut().enumerate() {
            let id = row.channel;
            old.extend(row.words.drain(..).map(|put| (id, Some(i), put)));
        }
        old.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.span.0.total_cmp(&b.2.span.0)));
        let mut new = Vec::new();
        let mut from = 0;
        for w in told {
            let (start, end) = (w.span.0 - EPS_S, w.span.1 + EPS_S);
            let passed =
                |o: &&(u32, _, Put)| o.0 < w.channel || (o.0 == w.channel && o.2.span.1 < start);
            from += old[from..].iter().take_while(passed).count();
            // a correction may join words, or part them: a word stands where one of those stood whose time it has
            let was = old[from..]
                .iter()
                .take_while(|o| o.0 == w.channel && o.2.span.0 <= end);
            let line = was.clone().find_map(|o| o.1);
            let same = was.clone().any(|o| o.2.word.reads_as(&w.word));
            let stamps = w.stamps.clone();
            let put = |word: LineWord| Put {
                word,
                span: w.span,
                stamps,
            };
            match line {
                Some(i) => self.rows[i].words.push(put(w.word)),
                None if same => self.out.push((w.channel, put(w.word))),
                None => new.push(w),
            }
        }
        for row in &mut self.rows {
            // a longer word may not fit: the least important ones go, of two the later one
            while !row.fits(letter_w) {
                let words = row.words.iter().enumerate().rev();
                let Some((k, _)) = words.min_by_key(|(_, put)| put.word.kind) else {
                    break;
                };
                self.out.push((row.channel, row.words.remove(k)));
            }
        }
        self.rows.retain(|row| !row.words.is_empty());
        new
    }

    /// Gives a new word its place, if there is one. `own` and `now` are the columns of the middle of its signal and of the moment when its end was
    /// known.
    fn place(&mut self, view: &LineView, w: Told<'_>, own: f64, now: f64) {
        let put = Put {
            word: w.word,
            span: w.span,
            stamps: w.stamps,
        };
        let width = put.word.letters() as f64 * view.letter_w;
        let room = view.room(put.word.hz, &w.ended.heard_hz);
        let Some(room) = room.filter(|r| width <= r.to - r.from) else {
            self.out.push((w.channel, put));
            return;
        };
        let row = Row {
            channel: w.channel,
            column: own,
            at_s: w.at_s,
            room,
            words: vec![put],
        };
        let Some(Found {
            row,
            longer,
            mut gone,
        }) = self.find(view, &row, now)
        else {
            self.out
                .extend(row.words.into_iter().map(|p| (row.channel, p)));
            return;
        };
        match longer {
            Some(i) => self.rows[i] = row,
            None => self.rows.push(row),
        }
        // the last one first: the numbers of the others stay
        gone.sort_unstable();
        for i in gone.into_iter().rev() {
            let Row { channel, words, .. } = self.rows.remove(i);
            self.out.extend(words.into_iter().map(|put| (channel, put)));
        }
    }

    /// A place for the line `new` of a word whose end was known at the column `now`: at its own height, at the end of the line before it, or above
    /// the lines that are in its way.
    fn find(&self, view: &LineView, new: &Row, now: f64) -> Option<Found> {
        let front = view.front.contains(&new.channel);
        let own = new.column;
        let step = LINE_H / view.row_h;
        let depth = |column: f64| (now - column) * view.row_h;
        let mut row = new.clone();
        let mut gone = Vec::new();
        while let Some((i, last)) = self.before(&row, &gone, view.letter_w) {
            // a line of its own that would wait at the top edge for the last one is only the next best
            if depth(last.column) - depth(own).max(LINE_TOP) >= LINE_H {
                break;
            }
            gone.push(i);
            let longer = last.with(&row, view.letter_w);
            if let Some(row) = longer.filter(|l| self.in_the_way(l, &gone, view).is_none()) {
                gone.pop();
                return Some(Found {
                    row,
                    longer: Some(i),
                    gone,
                });
            }
            if own - last.column >= step || row.rank(front) <= last.rank(front) {
                gone.pop();
                row.column = own.max(last.column + step);
                break;
            }
        }
        while let Some((i, other)) = self.in_the_way(&row, &gone, view) {
            if other.channel != row.channel {
                // what another station wrote stays, also when it matters less
                row.column = other.column + step;
            } else if row.rank(front) > other.rank(front) {
                gone.push(i);
            } else {
                return None;
            }
        }
        let ahead = (row.column - own) * view.row_h;
        let waits = row.rank(front) > 0 && ahead <= AHEAD_LIMIT;
        (ahead <= 0.0 || waits).then_some(Found {
            row,
            longer: None,
            gone,
        })
    }

    /// The last line of the station with an earlier word than that of `row`, if the two would stand over each other, and its number; those of `gone`
    /// do not count.
    fn before(&self, row: &Row, gone: &[usize], letter_w: f64) -> Option<(usize, &Row)> {
        let from_s = |r: &Row| r.words.first().map(|p| p.span.0);
        let rows = self.rows.iter().enumerate();
        rows.filter(|(i, r)| r.channel == row.channel && !gone.contains(i))
            .filter(|(_, r)| from_s(r) < from_s(row) && r.overlaps(row, letter_w))
            .max_by(|a, b| a.1.column.total_cmp(&b.1.column))
    }

    /// The highest line that `row` would touch, and its number; those of `gone` do not count.
    fn in_the_way(&self, row: &Row, gone: &[usize], view: &LineView) -> Option<(usize, &Row)> {
        let step = LINE_H / view.row_h - 1e-6; // the tolerance is that of the sums
        let rows = self.rows.iter().enumerate();
        rows.filter(|(i, r)| (r.column - row.column).abs() < step && !gone.contains(i))
            .filter(|(_, r)| r.overlaps(row, view.letter_w))
            .max_by(|a, b| a.1.column.total_cmp(&b.1.column))
    }

    /// The lines that are not older than `oldest`, a column. `look`: what a word of a channel, with the stamps of its letters, is drawn as.
    fn lines(
        &self,
        letter_w: f64,
        speed: &SpeedMap,
        oldest: f64,
        look: impl Fn(u32, &[f64], LetterKind) -> LetterKind,
    ) -> Vec<PictureLine> {
        let word = |channel: u32, p: &Put| LineWord {
            kind: look(channel, &p.stamps, p.word.kind),
            ..p.word.clone()
        };
        let rows = self.rows.iter().filter(|r| r.column >= oldest);
        rows.map(|r| PictureLine {
            channel: r.channel,
            x: r.across(letter_w).0,
            at_s: r.at_s,
            ahead: r.column - speed.column(r.at_s),
            words: r.words.iter().map(|p| word(r.channel, p)).collect(),
        })
        .collect()
    }
}

impl LetterLog {
    /// The lines of words on the vertical picture `view` whose oldest row is at the stream time `from_s`, in the order in which they were begun: draw
    /// them in this order with [`line_places`]. `highlights` are the marks of the alarms, as for [`LetterLog::layout`]. The log remembers where the
    /// words stand, so it can serve one vertical picture.
    pub fn lines(
        &mut self,
        view: &LineView,
        highlights: &[Highlight],
        from_s: f64,
    ) -> Vec<PictureLine> {
        let mut board = std::mem::take(&mut self.board);
        let lines = self.lines_on(&mut board, view, highlights, (from_s, f64::INFINITY));
        self.board = board;
        lines
    }

    /// The lines of words on a stopped picture that holds the stream times from `from_s` to `to_s` (FUNC8.5): a word that begins after it is
    /// not there. They have places of their own, which last while the picture stands and leave those of the live one as they are.
    pub fn lines_past(
        &mut self,
        view: &LineView,
        highlights: &[Highlight],
        (from_s, to_s): (f64, f64),
    ) -> Vec<PictureLine> {
        let (of, mut board) = std::mem::take(&mut self.past);
        let now = [from_s.to_bits(), to_s.to_bits()];
        if of != now {
            board = Board::default();
        }
        let lines = self.lines_on(&mut board, view, highlights, (from_s, to_s));
        self.past = (now, board);
        lines
    }

    fn lines_on(
        &self,
        board: &mut Board,
        view: &LineView,
        highlights: &[Highlight],
        (from_s, to_s): (f64, f64),
    ) -> Vec<PictureLine> {
        if !view.is_sane() {
            return Vec::new();
        }
        let mut told = Vec::new();
        for (&channel, st) in &self.stations {
            let own = own_calls(highlights, channel);
            told.extend(st.told(channel, self.ends.is_open(channel), view, &own, &self.turns));
        }
        told.retain(|w| w.at_s <= to_s);
        board.turn_to(view);
        let mut new = board.keep(told, view.letter_w);
        // in the order in which they ended; the stations stand in the order they appeared, and the sort keeps it
        new.sort_by(|a, b| a.ended.known_s.total_cmp(&b.ended.known_s));
        let oldest = self.speed.column(from_s) - LINE_TOP / view.row_h;
        for w in new {
            let own = self.speed.column(w.at_s);
            let now = self.speed.column(w.ended.known_s);
            if own >= oldest {
                board.place(view, w, own, now);
            }
        }
        let look = |channel, stamps: &[f64], kind| self.look(channel, stamps.iter().copied(), kind);
        board.lines(view.letter_w, &self.speed, oldest, look)
    }
}

impl Station {
    /// Its words that have ended, in the order they were read. `open`: the last one may still be keyed. `own`: the stamps between which the own
    /// callsign was heard. `turns`: when the dial of the radio was turned fast.
    fn told(
        &self,
        channel: u32,
        open: bool,
        view: &LineView,
        own: &[(f64, f64)],
        turns: &FastTurns,
    ) -> Vec<Told<'_>> {
        let mut items = self.reading(view.revised);
        if open {
            // the letters read since the last end belong to a word that is still being keyed; one that a correction added to the word before does not
            let end_s = self.ended.back().map_or(f64::NEG_INFINITY, |e| e.stamp_s);
            let read = self.items.iter().rev().filter_map(|it| match it {
                Item::Letter(l) => Some(l.time_s),
                Item::Gap(_) => None,
            });
            if let Some(from_s) = read.take_while(|t| *t > end_s + EPS_S).last() {
                while items.last().is_some_and(|it| it.time_s() > from_s - EPS_S) {
                    items.pop();
                }
            }
        }
        let words = words_of(&items, false, own, turns).into_iter();
        words
            .filter_map(|w| {
                let (first, last) = (w.letters.first()?, w.letters.last()?);
                let i = self
                    .ended
                    .partition_point(|e| e.stamp_s < first.time_s - EPS_S);
                let ended = self.ended.get(i).or(self.ended.back())?;
                // a word that went on after its end was told has the middle it had then
                let then = |l: &&Letter| l.time_s <= ended.stamp_s + EPS_S;
                let then = w.letters.iter().rev().find(then).unwrap_or(last);
                let letter = |l: &Letter| LineLetter {
                    text: l.text(view.unreadable_below),
                    uncertain: l.conf < view.uncertain_below || l.unread(view.unreadable_below),
                };
                Some(Told {
                    channel,
                    word: LineWord {
                        kind: w.kind,
                        hz: first.freq_hz,
                        letters: w.letters.iter().map(letter).collect(),
                    },
                    span: (first.time_s, last.time_s),
                    stamps: w.letters.iter().map(|l| l.time_s).collect(),
                    at_s: (first.at_s + then.at_s) / 2.0,
                    ended,
                })
            })
            .collect()
    }
}

/// Where the lines stand on a picture `height` points high: the number of each line and the middle of its height, points from the top edge. `depth`
/// says how far a stream time is below that edge (`None`: it is not known), `row_h` is the height of a row. A line that would touch one of the boxes
/// `taken` (left, top, right, bottom: the labels, the marks at the scale) is left out, and so is one that would stand over a line before it: at the
/// top edge it waits until that one has gone on.
pub fn line_places(
    lines: &[PictureLine],
    (letter_w, row_h, height): (f64, f64, f64),
    taken: &[[f64; 4]],
    depth: impl Fn(f64) -> Option<f64>,
) -> Vec<(usize, f64)> {
    let mut drawn: Vec<[f64; 4]> = Vec::new();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let own = depth(line.at_s).map(|d| d - line.ahead * row_h);
        let Some(own) = own.filter(|d| d.is_finite()) else {
            continue;
        };
        let y = own.max(LINE_TOP);
        let (top, bottom) = (y - LINE_H / 2.0, y + LINE_H / 2.0);
        if top > height {
            continue;
        }
        let (left, right) = (line.x, line.x + line.letters() as f64 * letter_w);
        let free = |b: &[f64; 4], play: f64| {
            left >= b[2] || right <= b[0] || top >= b[3] - play || bottom <= b[1] + play
        };
        // a picture has whole rows, so two lines stand a step apart only to the nearest row; the letters are lower than their lines by more than that
        if taken.iter().all(|b| free(b, 1e-6)) && drawn.iter().all(|b| free(b, row_h)) {
            drawn.push([left, top, right, bottom]);
            out.push((i, y));
        }
    }
    out
}

#[cfg(test)]
mod tests;
