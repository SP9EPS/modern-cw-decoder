//! Quiet places to call CQ (FUNC4.1b): the parts of the received slice with the least power, averaged with a decay time of 60 s, each
//! with its reason.
//!
//! "Quiet" means only "nothing is heard here at our place": a station we do not hear may work there, so the operator always asks
//! `QRL?` first. When no place is quiet the list is empty. The module sends nothing and tunes nothing.
//!
//! It reads rows of the spectrum only. A map of the occupied frequencies made from the decoded stations was measured first and was
//! worse (`docs/results/func4-wolne-miejsce.md`). Rules and limits: `docs/QUESTIONS.md`, "FUNC4.1b".

/// Decay time of the average, seconds.
pub const AVERAGE_S: f64 = 60.0;
/// Half of the window whose power counts for a place, Hz.
pub const WINDOW_HZ: f64 = 400.0;
/// Smallest distance between two proposals, Hz.
pub const SPACING_HZ: f64 = 500.0;
/// Nothing is proposed before this many seconds of listening.
pub const MIN_LISTENED_S: f64 = 120.0;
/// A place is not quiet when the average of any column of its window is more than this over the own floor of the column, dB.
pub const MAX_OVER_FLOOR_DB: f64 = 1.5;
/// With a smaller part of the slice quiet than this, nothing is proposed: in such a crowd a place that seems quiet is mostly one of a
/// station that pauses or is very weak (measured: some 60 % of them).
pub const MIN_QUIET_PART: f64 = 0.03;
/// Averaging time of the own floor of a column, seconds: the floor is the least such average so far, so the noise need not be equal
/// along the slice, and the pauses of a station that calls CQ are enough to know it.
const OWN_FLOOR_S: f64 = 20.0;
/// The own floor of a column is at most this over the floor of the slice, dB: a carrier that never stops is no floor.
const OWN_FLOOR_MAX_DB: f64 = 4.0;
/// The floor is this part of the columns in ascending order of power.
const FLOOR_PART: f64 = 0.1;
/// A row this much over the floor in a column is a signal, dB (as the gate of the wideband detector).
const SOUND_DB: f64 = 12.0;
/// An average this much over the floor is a neighbour, dB.
const NEIGHBOUR_DB: f64 = 3.0;
/// Another signal begins where the average has fallen by this much after a top, dB.
const NEIGHBOUR_FALL_DB: f64 = 6.0;

/// A neighbour is strong from this average over the floor of a column of 40 Hz, dB.
pub const STRONG_DB: f64 = 15.0;

/// The averaged signal nearest to a proposal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Neighbour {
    /// Its frequency minus the frequency of the proposal, Hz.
    pub offset_hz: f64,
    /// Its average power over the floor, dB.
    pub over_floor_db: f64,
}

impl Neighbour {
    /// Whether it is strong ([`STRONG_DB`]).
    pub fn strong(&self) -> bool {
        self.over_floor_db >= STRONG_DB
    }
}

/// A place to call CQ and why.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuietPlace {
    /// Frequency, Hz.
    pub freq_hz: f64,
    /// The highest average of a column of the window over its floor, dB.
    pub over_floor_db: f64,
    /// Seconds of listening since a signal was last seen in the window (since the start when there was none).
    pub quiet_s: f64,
    /// The nearest signal, if there is one in the slice.
    pub neighbour: Option<Neighbour>,
}

/// Average power of the columns of a spectrum. Rows heard during the own transmission are not given to it; after a change of the
/// centre of the receiver a new one is made.
#[derive(Clone, Debug)]
pub struct QuietPlaces {
    first_hz: f64,
    col_hz: f64,
    max_over_db: f64,
    listened_s: f64,
    /// Average power of every column.
    avg: Vec<f64>,
    /// Fast average of every column, and the least it was.
    fast: Vec<f64>,
    own_floor: Vec<f64>,
    /// Seconds of listening at the last signal of every column.
    sound_s: Vec<f64>,
    /// Floor of the averages at the last row.
    floor: f64,
}

impl QuietPlaces {
    /// A spectrum of `cols` columns `col_hz` wide; `first_hz` is the middle of the first.
    pub fn new(first_hz: f64, col_hz: f64, cols: usize) -> Self {
        QuietPlaces {
            first_hz,
            col_hz,
            max_over_db: MAX_OVER_FLOOR_DB,
            listened_s: 0.0,
            avg: vec![0.0; cols],
            fast: vec![0.0; cols],
            own_floor: vec![f64::INFINITY; cols],
            sound_s: vec![0.0; cols],
            floor: 0.0,
        }
    }

    /// The first and the last frequency listened to, Hz.
    pub fn range_hz(&self) -> (f64, f64) {
        let span = self.avg.len().saturating_sub(1) as f64 * self.col_hz;
        (self.first_hz, self.first_hz + span)
    }

    /// The same with another limit in place of [`MAX_OVER_FLOOR_DB`] (measurements).
    pub fn with_max_over_db(mut self, db: f64) -> Self {
        self.max_over_db = db;
        self
    }

    /// Seconds listened to so far.
    pub fn listened_s(&self) -> f64 {
        self.listened_s
    }

    /// Adds a row of `dt_s` seconds, dB per column. A row of another width or with a bad number is left out.
    pub fn push_row(&mut self, dt_s: f64, db: &[f32]) {
        let good = db.len() == self.avg.len() && db.iter().all(|x| x.is_finite());
        if !good || db.is_empty() || !(dt_s > 0.0 && dt_s.is_finite()) {
            return;
        }
        self.listened_s += dt_s;
        // A plain average at first, so that the first row does not count for a minute.
        let part = |tau_s: f64| (1.0 - (-dt_s / tau_s).exp()).max(dt_s / self.listened_s);
        let (slow, fast) = (part(AVERAGE_S), part(OWN_FLOOR_S));
        for (c, &x) in db.iter().enumerate() {
            let p = 10f64.powf(f64::from(x) / 10.0);
            self.avg[c] += slow * (p - self.avg[c]);
            self.fast[c] += fast * (p - self.fast[c]);
            if self.listened_s >= OWN_FLOOR_S {
                self.own_floor[c] = self.own_floor[c].min(self.fast[c]);
            }
        }
        let mut sorted = self.avg.clone();
        let n = ((sorted.len() - 1) as f64 * FLOOR_PART) as usize;
        self.floor = *sorted.select_nth_unstable_by(n, f64::total_cmp).1;
        let loud = 10.0 * self.floor.max(f64::MIN_POSITIVE).log10() + SOUND_DB;
        for (s, &x) in self.sound_s.iter_mut().zip(db) {
            if f64::from(x) >= loud {
                *s = self.listened_s;
            }
        }
    }

    /// The average of column `c` over its floor, dB.
    fn over_floor_db(&self, c: usize) -> f64 {
        let most = self.floor * 10f64.powf(OWN_FLOOR_MAX_DB / 10.0);
        let min = f64::MIN_POSITIVE;
        10.0 * (self.avg[c].max(min) / self.own_floor[c].min(most).max(min)).log10()
    }

    /// At most `limit` quiet places inside `ranges` (Hz, both ends included; [`crate::bandplan::cq_ranges`]), the quietest first; among equals the one nearer to `around_hz`. The
    /// whole window of a place must lie in the slice: what is beyond its edge is not known.
    pub fn places(&self, ranges: &[(f64, f64)], around_hz: f64, limit: usize) -> Vec<QuietPlace> {
        self.refresh(&[], ranges, around_hz, limit)
    }

    /// The same for a list that is on the screen: the places `shown` that are still quiet stay, in their order and at their frequency,
    /// with new numbers; in the place of each of the others comes the best new one.
    pub fn refresh(
        &self,
        shown: &[QuietPlace],
        ranges: &[(f64, f64)],
        around_hz: f64,
        limit: usize,
    ) -> Vec<QuietPlace> {
        let n = self.avg.len();
        let half = (WINDOW_HZ / self.col_hz).ceil();
        if self.listened_s < MIN_LISTENED_S || !(half >= 0.0 && half < n as f64) {
            return Vec::new();
        }
        let half = half as usize;
        let over: Vec<f64> = (0..n).map(|c| self.over_floor_db(c)).collect();
        let freq = |c: usize| self.first_hz + c as f64 * self.col_hz;
        let mut found: Vec<(f64, usize)> = (half..n.saturating_sub(half))
            .map(|c| {
                let window = &over[c - half..=c + half];
                (window.iter().copied().fold(f64::MIN, f64::max), c)
            })
            .filter(|x| x.0 <= self.max_over_db)
            .collect();
        if (found.len() as f64) < MIN_QUIET_PART * n.saturating_sub(2 * half) as f64 {
            return Vec::new();
        }
        found.retain(|x| {
            let f = freq(x.1);
            ranges.iter().any(|r| f >= r.0 && f <= r.1)
        });
        let away = |c: usize| (freq(c) - around_hz).abs();
        found.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then(away(a.1).total_cmp(&away(b.1)))
                .then(a.1.cmp(&b.1))
        });
        let mut slots: Vec<Option<(f64, usize)>> = shown
            .iter()
            .take(limit)
            .map(|p| {
                let same = |x: &&(f64, usize)| (freq(x.1) - p.freq_hz).abs() < 0.5 * self.col_hz;
                found.iter().find(same).copied()
            })
            .collect();
        slots.resize(limit.min(found.len().max(shown.len())), None);
        for &x in &found {
            let Some(empty) = slots.iter().position(Option::is_none) else {
                break;
            };
            let near = |o: &(f64, usize)| (freq(o.1) - freq(x.1)).abs() < SPACING_HZ;
            if !slots.iter().flatten().any(near) {
                slots[empty] = Some(x);
            }
        }
        slots
            .into_iter()
            .flatten()
            .map(|(over_floor_db, c)| {
                let last = self.sound_s[c - half..=c + half]
                    .iter()
                    .copied()
                    .fold(0.0, f64::max);
                QuietPlace {
                    freq_hz: freq(c),
                    over_floor_db,
                    quiet_s: self.listened_s - last,
                    neighbour: self.neighbour(c),
                }
            })
            .collect()
    }

    /// The nearest signal to column `c`. What is met first is the skirt of a strong one: its place and level are those of its top, before
    /// the average falls by [`NEIGHBOUR_FALL_DB`] or to the noise.
    fn neighbour(&self, c: usize) -> Option<Neighbour> {
        let n = self.avg.len();
        let near = (0..n)
            .filter(|&k| self.over_floor_db(k) >= NEIGHBOUR_DB)
            .min_by_key(|k| k.abs_diff(c))?;
        let mut top = (near, self.over_floor_db(near));
        for d in 1..n {
            let k = if near > c {
                near + d
            } else {
                near.wrapping_sub(d)
            };
            if near == c || k >= n {
                break;
            }
            let db = self.over_floor_db(k);
            if db < NEIGHBOUR_DB || db < top.1 - NEIGHBOUR_FALL_DB {
                break;
            }
            if db > top.1 {
                top = (k, db);
            }
        }
        Some(Neighbour {
            offset_hz: (top.0 as f64 - c as f64) * self.col_hz,
            over_floor_db: top.1,
        })
    }

    /// What is known of one frequency, whether it is a proposal or not; `None` when its window is not all heard.
    pub fn at(&self, freq_hz: f64) -> Option<Here> {
        let half = (WINDOW_HZ / self.col_hz).ceil();
        let c = ((freq_hz - self.first_hz) / self.col_hz).round();
        if !(half >= 0.0 && c >= half && c + half < self.avg.len() as f64) {
            return None;
        }
        let (c, half) = (c as usize, half as usize);
        let last = self.sound_s[c - half..=c + half]
            .iter()
            .copied()
            .fold(0.0, f64::max);
        let quiet_s = self.listened_s - last;
        Some(Here {
            quiet_s,
            busy: last > 0.0 && quiet_s < HERE_NOW_S,
            neighbour: self.neighbour(c),
        })
    }
}

/// The seconds of a row given to [`QuietFeed`].
pub const ROW_S: f64 = 1.0;
/// The seconds after an own transmission that do not count.
pub const AFTER_SENDING_S: f64 = 1.0;
/// The part of the columns of a row, in ascending order, that is its noise.
const ROW_FLOOR_PART: f64 = 0.1;

/// Gives the rows of a receiver to [`QuietPlaces`]: each over its own noise, so that a change of the noise of the band or of the gain
/// does not make every place busy, and without those of the own transmission. The word that the radio transmits comes late, so a row
/// waits for the next one.
#[derive(Clone, Debug, Default)]
pub struct QuietFeed {
    quiet: Option<QuietPlaces>,
    waiting: Option<(f64, Vec<f32>)>,
    skip_s: f64,
}

impl QuietFeed {
    /// Takes a row of `dt_s` seconds, dB per column of `col_hz`, the first at `first_hz`; `sending` says whether the radio transmitted at any
    /// time since the row before. Another first column, width or number of columns starts the listening again.
    pub fn push_row(&mut self, first_hz: f64, col_hz: f64, dt_s: f64, db: &[f32], sending: bool) {
        let same = self.quiet.as_ref().is_some_and(|q| {
            (q.first_hz - first_hz).abs() < 0.5
                && (q.col_hz - col_hz).abs() < 1e-6
                && q.avg.len() == db.len()
        });
        if !same {
            self.quiet = Some(QuietPlaces::new(first_hz, col_hz, db.len()));
            self.waiting = None;
        }
        if sending {
            self.waiting = None;
            self.skip_s = AFTER_SENDING_S;
            return;
        }
        // a row of the receiver is a little shorter than its nominal time: what is left of the pause by less than half a row takes no other row
        if self.skip_s > 0.5 * dt_s {
            self.skip_s -= dt_s;
            return;
        }
        let mut sorted = db.to_vec();
        let floor = if sorted.is_empty() {
            0.0
        } else {
            let k = ((sorted.len() - 1) as f64 * ROW_FLOOR_PART) as usize;
            *sorted.select_nth_unstable_by(k, f32::total_cmp).1
        };
        let over = db.iter().map(|x| x - floor).collect();
        if let (Some((dt, row)), Some(q)) = (self.waiting.replace((dt_s, over)), &mut self.quiet) {
            q.push_row(dt, &row);
        }
    }

    /// What was listened to so far; `None` before the first row.
    pub fn quiet(&self) -> Option<&QuietPlaces> {
        self.quiet.as_ref()
    }

    /// Forgets everything: the receiver stopped or lost its stream.
    pub fn reset(&mut self) {
        *self = QuietFeed::default();
    }
}

/// Time constant of the average of [`QuietHere`], seconds.
const HERE_AVERAGE_S: f64 = 1.0;
/// A column whose average is this much over the medians on both sides is a signal, dB.
const HERE_SOUND_DB: f64 = 6.0;
/// The part of the spectrum on each side the medians are taken from, Hz.
const HERE_SIDE_HZ: f64 = 250.0;
/// The columns next to a signal are still the signal, Hz.
const HERE_GUARD_HZ: f64 = 20.0;
/// A signal heard within this time is heard now, seconds.
pub const HERE_NOW_S: f64 = 10.0;
/// The nearest signal is one heard within this time, seconds.
const HERE_NEAR_S: f64 = 30.0;
/// A row of the sound waits so long to see that no own transmission began in it, and as long after one nothing counts, seconds.
const HERE_HOLD_S: f64 = 0.6;
/// The spectrum rows of the engine: the width of a bin (Hz), the bins above the zeroth and the time of a row (seconds).
const AUDIO_COL_HZ: f64 = 7.8125;
const AUDIO_COLS: usize = 512;
const AUDIO_ROW_S: f64 = 0.032;
/// How often the signals are looked for, seconds.
const HERE_LOOK_S: f64 = 0.25;
/// Columns of the sound are this much narrower than those of [`QuietPlaces`] in effect, so a signal is so much more over the noise, dB.
const HERE_NARROW_DB: f64 = 5.3;

/// What is known of the frequency the radio is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Here {
    /// Seconds without a signal within [`WINDOW_HZ`], at most those listened to.
    pub quiet_s: f64,
    /// Whether a signal is heard in the window now ([`HERE_NOW_S`]).
    pub busy: bool,
    /// The nearest signal: within the window while one is heard there ([`HERE_NOW_S`]), else the nearest one outside it.
    pub neighbour: Option<Neighbour>,
}

/// Listens to the sound of the radio, for the operator without a wide receiver: how long nothing is heard on the own tone. A signal is a
/// narrow column over the noise on both sides of it in the same row, so neither the edge of a filter nor the gain control of the radio
/// looks like one.
#[derive(Clone, Debug)]
pub struct QuietHere {
    first_hz: f64,
    col_hz: f64,
    listened_s: f64,
    look_s: f64,
    waiting: std::collections::VecDeque<(f64, Vec<f32>)>,
    waiting_s: f64,
    skip_s: f64,
    avg: Vec<f64>,
    /// The time of the last signal in each column and its level, dB.
    sound: Vec<Option<(f64, f64)>>,
}

impl Default for QuietHere {
    fn default() -> Self {
        QuietHere::audio()
    }
}

impl QuietHere {
    /// For the spectrum rows of the engine ([`QuietHere::push_audio`]).
    pub fn audio() -> QuietHere {
        QuietHere::new(AUDIO_COL_HZ, AUDIO_COL_HZ, AUDIO_COLS)
    }

    /// Adds a spectrum row of the engine (513 bins of linear power from 0 Hz, every 256 samples of 8000 a second).
    pub fn push_audio(&mut self, bins: &[f32], sending: bool) {
        self.push_row(AUDIO_ROW_S, bins.get(1..).unwrap_or_default(), sending);
    }

    /// A spectrum of `cols` columns `col_hz` wide; `first_hz` is the middle of the first.
    pub fn new(first_hz: f64, col_hz: f64, cols: usize) -> Self {
        QuietHere {
            first_hz,
            col_hz,
            listened_s: 0.0,
            look_s: 0.0,
            waiting: std::collections::VecDeque::new(),
            waiting_s: 0.0,
            skip_s: 0.0,
            avg: vec![0.0; cols],
            sound: vec![None; cols],
        }
    }

    /// The radio is somewhere else: nothing heard before counts.
    pub fn reset(&mut self) {
        *self = QuietHere::new(self.first_hz, self.col_hz, self.avg.len());
    }

    /// Adds a row of `dt_s` seconds, linear power per column; `sending`: the radio transmits.
    pub fn push_row(&mut self, dt_s: f64, power: &[f32], sending: bool) {
        let good = power.len() == self.avg.len() && power.iter().all(|x| x.is_finite());
        if !good || !(dt_s > 0.0 && dt_s.is_finite()) {
            return;
        }
        if sending {
            self.waiting.clear();
            self.waiting_s = 0.0;
            self.skip_s = HERE_HOLD_S;
            return;
        }
        if self.skip_s > 0.0 {
            self.skip_s -= dt_s;
            return;
        }
        // no row is so long that this takes more memory than a second of sound
        self.waiting.push_back((dt_s, power.to_vec()));
        self.waiting_s += dt_s;
        while self.waiting_s > HERE_HOLD_S {
            let Some((dt, row)) = self.waiting.pop_front() else {
                break;
            };
            self.waiting_s -= dt;
            self.take_row(dt, &row);
        }
    }

    fn take_row(&mut self, dt_s: f64, power: &[f32]) {
        self.listened_s += dt_s;
        self.look_s += dt_s;
        let part = (1.0 - (-dt_s / HERE_AVERAGE_S).exp()).max(dt_s / self.listened_s);
        for (a, &p) in self.avg.iter_mut().zip(power) {
            *a += part * (f64::from(p) - *a);
        }
        if self.listened_s < HERE_AVERAGE_S || self.look_s < HERE_LOOK_S {
            return;
        }
        self.look_s = 0.0;
        let (side, guard) = (
            (HERE_SIDE_HZ / self.col_hz) as usize,
            (HERE_GUARD_HZ / self.col_hz).ceil() as usize,
        );
        let median = |v: &[f64]| {
            let mut v = v.to_vec();
            let k = v.len() / 2;
            (!v.is_empty()).then(|| *v.select_nth_unstable_by(k, f64::total_cmp).1)
        };
        for c in 0..self.avg.len() {
            let left = median(&self.avg[c.saturating_sub(side)..c.saturating_sub(guard)]);
            let right = median(
                self.avg
                    .get(c + guard + 1..(c + side + 1).min(self.avg.len()))
                    .unwrap_or_default(),
            );
            let (Some(l), Some(r)) = (left, right) else {
                continue;
            };
            let over = self.avg[c].max(f64::MIN_POSITIVE) / l.max(r).max(f64::MIN_POSITIVE);
            let db = 10.0 * over.log10();
            if db >= HERE_SOUND_DB && self.avg[c] > 0.0 {
                self.sound[c] = Some((self.listened_s, db - HERE_NARROW_DB));
            }
        }
    }

    /// What is known of the tone `tone_hz`; `None` before anything was heard or when the tone is not in the spectrum.
    pub fn at(&self, tone_hz: f64) -> Option<Here> {
        let top = self.first_hz + self.avg.len() as f64 * self.col_hz;
        if self.listened_s < HERE_AVERAGE_S || !(tone_hz >= self.first_hz && tone_hz <= top) {
            return None;
        }
        let signals = || {
            self.sound.iter().enumerate().filter_map(|(c, s)| {
                let off = self.first_hz + c as f64 * self.col_hz - tone_hz;
                s.map(|(at, db)| (off, self.listened_s - at, db))
            })
        };
        let inside = |off: f64| off.abs() <= WINDOW_HZ;
        let quiet_s = signals()
            .filter(|s| inside(s.0))
            .map(|s| s.1)
            .fold(self.listened_s, f64::min);
        let now = quiet_s < HERE_NOW_S && signals().any(|s| inside(s.0));
        let near = signals()
            .filter(|s| inside(s.0) == now && s.1 < if now { HERE_NOW_S } else { HERE_NEAR_S })
            .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
        // the columns of one signal: its middle is the strongest of them. A gap in the sound makes a strong signal wider than one look
        // around the nearest column, so from the strongest column the look is repeated until nothing beside is stronger
        let strongest_by = |at: (f64, f64, f64)| {
            signals()
                .filter(|s| (s.0 - at.0).abs() <= 2.0 * HERE_GUARD_HZ && s.1 <= HERE_NEAR_S)
                .max_by(|a, b| a.2.total_cmp(&b.2))
                .filter(|s| s.2 > at.2)
        };
        let neighbour = near.map(|n| {
            let mut top = n;
            while let Some(higher) = strongest_by(top) {
                top = higher;
            }
            Neighbour {
                offset_hz: top.0,
                over_floor_db: top.2,
            }
        });
        Some(Here {
            quiet_s,
            busy: now,
            neighbour,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const F0: f64 = 14_020_000.0;
    const COL: f64 = 40.0;

    /// 8 kHz of the band: signals `(column, dB)` over a flat floor of -100 dB.
    fn row(signals: &[(usize, f32)]) -> Vec<f32> {
        let mut r = vec![-100.0; 200];
        for &(c, db) in signals {
            r[c] = -100.0 + db;
        }
        r
    }

    fn feed(q: &mut QuietPlaces, seconds: usize, signals: &[(usize, f32)]) {
        for _ in 0..seconds {
            q.push_row(1.0, &row(signals));
        }
    }

    fn quiet() -> QuietPlaces {
        QuietPlaces::new(F0, COL, 200)
    }

    fn ask(q: &QuietPlaces, limit: usize) -> Vec<QuietPlace> {
        q.places(&[(F0, F0 + 8000.0)], F0 + 4000.0, limit)
    }

    #[test]
    fn a_tone_in_the_rows_of_the_engine_is_a_signal_at_its_frequency() {
        let mut h = QuietHere::default();
        let mut bins = vec![1.0f32; 513];
        for _ in 0..200 {
            h.push_audio(&bins, false);
        }
        assert!(!h.at(600.0).unwrap().busy);
        bins[77] = 1e4; // 601.6 Hz
        for _ in 0..200 {
            h.push_audio(&bins, false);
        }
        assert!(h.at(600.0).unwrap().busy);
        let beside = h.at(1300.0).unwrap();
        assert!(!beside.busy);
        assert!((beside.neighbour.unwrap().offset_hz + 698.4).abs() < 8.0);
        // a row of another kind is none
        h.push_audio(&[], false);
    }

    #[test]
    fn nothing_is_proposed_before_two_minutes() {
        let mut q = quiet();
        feed(&mut q, 119, &[]);
        assert!(ask(&q, 3).is_empty());
        feed(&mut q, 1, &[]);
        let p = ask(&q, 3);
        assert_eq!(p.len(), 3);
        assert!((p[0].freq_hz - F0 - 4000.0).abs() < 1e-6);
        assert!((q.listened_s() - 120.0).abs() < 1e-9);
        assert!(p[0].neighbour.is_none() && (p[0].quiet_s - 120.0).abs() < 1e-9);
    }

    #[test]
    fn places_keep_away_from_signals_and_from_each_other() {
        let mut q = quiet();
        feed(&mut q, 200, &[(100, 30.0), (40, 15.0)]);
        let p = ask(&q, 5);
        assert!(p.len() >= 3);
        for (i, a) in p.iter().enumerate() {
            for c in [40.0, 100.0] {
                assert!((a.freq_hz - F0 - c * COL).abs() > WINDOW_HZ);
            }
            for b in &p[..i] {
                assert!((a.freq_hz - b.freq_hz).abs() >= SPACING_HZ);
            }
        }
        let n = p[0].neighbour.unwrap();
        assert!((p[0].freq_hz + n.offset_hz - F0 - 100.0 * COL).abs() < 1e-6);
        assert!((n.over_floor_db - 26.0).abs() < 0.1);
    }

    #[test]
    fn a_full_slice_has_no_quiet_place() {
        let mut q = quiet();
        let all: Vec<(usize, f32)> = (0..200).step_by(6).map(|c| (c, 20.0)).collect();
        for _ in 0..10 {
            feed(&mut q, 25, &all);
            feed(&mut q, 5, &[]);
        }
        assert!(ask(&q, 3).is_empty());
        let any = q.with_max_over_db(100.0);
        assert_eq!(ask(&any, 3).len(), 3);
    }

    #[test]
    fn one_gap_in_a_crowd_is_not_proposed() {
        let mut q = quiet();
        // Stations everywhere but around column 100, where only three places have a quiet window.
        let all: Vec<(usize, f32)> = (0..200)
            .filter(|c| c % 6 == 0 && (*c < 89 || *c > 111))
            .chain([88, 112])
            .map(|c| (c, 20.0))
            .collect();
        for _ in 0..10 {
            feed(&mut q, 25, &all);
            feed(&mut q, 5, &[]);
        }
        assert!(ask(&q, 3).is_empty());
    }

    #[test]
    fn uneven_noise_is_no_signal_but_a_steady_carrier_is() {
        let mut q = quiet();
        let hum: Vec<(usize, f32)> = (0..200).map(|c| (c, (c % 4) as f32)).collect();
        feed(&mut q, 200, &hum);
        assert_eq!(ask(&q, 3).len(), 3);
        let mut q = quiet();
        feed(&mut q, 200, &[(100, 10.0)]);
        let f = F0 + 100.0 * COL;
        assert!(q.places(&[(f, f)], f, 1).is_empty());
    }

    #[test]
    fn the_silence_is_counted_from_the_last_signal() {
        let mut q = quiet();
        feed(&mut q, 60, &[(100, 13.0)]);
        feed(&mut q, 600, &[]);
        let f = F0 + 100.0 * COL;
        let p = q.places(&[(f, f)], f, 1);
        assert!((p[0].quiet_s - 600.0).abs() < 1e-9);
    }

    #[test]
    fn the_range_and_the_edges_are_respected() {
        let mut q = quiet();
        feed(&mut q, 200, &[]);
        let p = q.places(&[(F0 + 1000.0, F0 + 1600.0)], F0, 9);
        assert_eq!(p.len(), 2);
        assert!((p[0].freq_hz - F0 - 1000.0).abs() < 1e-6);
        assert!(q.places(&[(F0, F0 + 390.0)], F0, 9).is_empty());
        assert!(q.places(&[(F0 + 2.0, F0 + 1.0)], F0, 9).is_empty());
        assert!(QuietPlaces::new(F0, COL, 0)
            .places(&[(F0, F0)], F0, 1)
            .is_empty());
    }

    #[test]
    fn bad_rows_are_left_out() {
        let mut q = quiet();
        q.push_row(1.0, &[0.0; 3]);
        q.push_row(1.0, &row(&[(5, f32::NAN)]));
        q.push_row(0.0, &row(&[]));
        q.push_row(f64::NAN, &row(&[]));
        assert!(q.listened_s() < 1e-12);
    }

    fn place_hz(q: &[QuietPlace]) -> Vec<i64> {
        q.iter().map(|p| p.freq_hz.round() as i64).collect()
    }

    #[test]
    fn a_place_on_the_screen_stays_in_its_row_until_it_is_not_quiet() {
        let mut q = quiet();
        feed(&mut q, 150, &[]);
        let ranges = [(F0, F0 + 8000.0)];
        let first = ask(&q, 3);
        assert_eq!(first.len(), 3);
        // another place is now the nearest to the radio: the list on the screen does not move
        let same = q.refresh(&first, &ranges, F0 + 1000.0, 3);
        assert_eq!(place_hz(&same), place_hz(&first));
        // a station on the first one: only its row changes
        let c = ((first[0].freq_hz - F0) / COL).round() as usize;
        feed(&mut q, 30, &[(c, 20.0)]);
        let next = q.refresh(&first, &ranges, F0 + 4000.0, 3);
        let (a, b) = (place_hz(&first), place_hz(&next));
        assert_eq!((b.len(), &b[1..]), (3, &a[1..]));
        assert!((b[0] - a[0]).abs() > 400, "{a:?} {b:?}");
        assert!(q.refresh(&first, &ranges, F0, 0).is_empty());
    }

    #[test]
    fn the_noise_of_the_band_and_the_gain_do_not_take_the_places_away() {
        let mut f = QuietFeed::default();
        let shifted = |db: f32| {
            row(&[(100, 20.0)])
                .iter()
                .map(|x| x + db)
                .collect::<Vec<_>>()
        };
        for (db, n) in [(0.0, 100), (3.0, 100), (-15.0, 100), (12.0, 100)] {
            for _ in 0..n {
                f.push_row(F0, COL, 2.0, &shifted(db), false);
            }
            let got = f.quiet().map(|q| ask(q, 3)).unwrap();
            assert_eq!(got.len(), 3, "{db}");
            assert!(got.iter().all(|p| (p.freq_hz - F0 - 4000.0).abs() > 400.0));
        }
        // the receiver goes elsewhere: the listening starts again
        f.push_row(F0 + 10_000.0, COL, 2.0, &shifted(0.0), false);
        assert!(f.quiet().unwrap().listened_s() < 1.0);
        f.reset();
        assert!(f.quiet().is_none());
    }

    #[test]
    fn the_own_transmission_and_what_is_next_to_it_is_not_listened_to() {
        let mut f = QuietFeed::default();
        for _ in 0..140 {
            f.push_row(F0, COL, 1.0, &row(&[]), false);
        }
        let before = f.quiet().unwrap().clone();
        assert!((before.listened_s() - 139.0).abs() < 1e-9, "one row waits");
        // it began in a row that nobody knew of yet: that row waited and is thrown away
        let own = row(&[(60, 70.0)]);
        f.push_row(F0, COL, 1.0, &own, false);
        assert!((f.quiet().unwrap().listened_s() - 140.0).abs() < 1e-9);
        for _ in 0..5 {
            f.push_row(F0, COL, 1.0, &own, true);
        }
        // its end is still in the row after it
        f.push_row(F0, COL, 1.0, &own, false);
        for _ in 0..3 {
            f.push_row(F0, COL, 1.0, &row(&[]), false);
        }
        let q = f.quiet().unwrap();
        assert!((q.listened_s() - 142.0).abs() < 1e-9);
        assert!((q.over_floor_db(60)).abs() < 1e-6, "nothing of it is left");
    }

    /// Rows of the sound as the engine gives them: noise with a filter, keyed signals `(Hz, dB over the noise of a column)`.
    struct Sound {
        here: QuietHere,
        rng: cw_core::rng::Rng,
        t: f64,
    }

    impl Sound {
        const DT: f64 = 0.032;
        fn new() -> Self {
            Sound {
                here: QuietHere::new(203.125, 7.8125, 486),
                rng: cw_core::rng::Rng::from_seed(5),
                t: 0.0,
            }
        }
        fn play(&mut self, seconds: f64, filter: (f64, f64), gain: f32, signals: &[(f64, f64)]) {
            for _ in 0..(seconds / Self::DT) as usize {
                self.t += Self::DT;
                let on = ((self.t / 0.12) as u64).is_multiple_of(2);
                let row: Vec<f32> = (0..486)
                    .map(|c| {
                        let f = 203.125 + 7.8125 * f64::from(c);
                        let pass = if f >= filter.0 && f <= filter.1 {
                            1.0
                        } else {
                            1e-4
                        };
                        let noise = -self.rng.f64().max(1e-12).ln();
                        let s: f64 = signals
                            .iter()
                            .filter(|s| on && (s.0 - f).abs() < 8.0)
                            .map(|s| 10f64.powf(s.1 / 10.0))
                            .sum();
                        (pass * (noise + s)) as f32 * gain
                    })
                    .collect();
                self.here.push_row(Self::DT, &row, false);
            }
        }
    }

    #[test]
    fn the_radio_on_a_quiet_frequency_hears_nothing_with_any_filter() {
        let wide = (300.0, 2700.0);
        for filter in [wide, (450.0, 950.0), (0.0, 4000.0)] {
            let mut s = Sound::new();
            s.play(600.0, filter, 1.0, &[]);
            let h = s.here.at(700.0).unwrap();
            assert!(
                h.quiet_s > 595.0 && h.neighbour.is_none(),
                "{filter:?} {h:?}"
            );
        }
        // the noise steps with the gain control
        let mut s = Sound::new();
        for k in 0..30 {
            s.play(5.0, wide, if k % 2 == 0 { 1.0 } else { 0.02 }, &[]);
        }
        assert!(s.here.at(700.0).unwrap().neighbour.is_none());
    }

    #[test]
    fn a_station_on_the_frequency_and_one_beside_it_are_told_apart() {
        let wide = (300.0, 2700.0);
        let mut s = Sound::new();
        assert!(s.here.at(700.0).is_none(), "nothing heard yet");
        s.play(60.0, wide, 1.0, &[(820.0, 13.0), (1700.0, 40.0)]);
        let h = s.here.at(700.0).unwrap();
        let n = h.neighbour.unwrap();
        assert!(
            h.busy && (n.offset_hz - 120.0).abs() < 12.0 && !n.strong(),
            "{h:?}"
        );
        // it stops: the time runs from there, and the nearest one is the strong one outside the window
        s.play(180.0, wide, 1.0, &[(1700.0, 40.0)]);
        let h = s.here.at(700.0).unwrap();
        let n = h.neighbour.unwrap();
        assert!(!h.busy && (h.quiet_s - 180.0).abs() < 8.0, "{h:?}");
        assert!((n.offset_hz - 1000.0).abs() < 12.0 && n.strong(), "{h:?}");
        // that one stops too
        s.play(40.0, wide, 1.0, &[]);
        assert!(s.here.at(700.0).unwrap().neighbour.is_none());
        s.here.reset();
        assert!(s.here.at(700.0).is_none());
        s.play(20.0, wide, 1.0, &[]);
        assert!(s.here.at(700.0).unwrap().quiet_s < 21.0 && s.here.at(9000.0).is_none());
        // bad rows are left out
        s.here.push_row(0.032, &[1.0; 3], false);
        s.here.push_row(0.032, &[f32::NAN; 486], false);
        // the own transmission is not heard as a station, also in the moment before the radio told of it
        let own: Vec<f32> = (0..486).map(|c| if c == 63 { 1e6 } else { 1.0 }).collect();
        for k in 0..200 {
            s.here.push_row(0.032, &own, k > 12);
        }
        s.here.push_row(0.032, &own, false);
        assert!(s.here.at(700.0).unwrap().quiet_s < 21.0);
    }

    /// The rows of a receiver are not exactly a second long: one of them is left out after an own transmission, not two.
    #[test]
    fn a_row_a_little_shorter_than_a_second_costs_no_second_row_after_sending() {
        for dt in [0.9813, 1.0, 1.02] {
            let mut feed = QuietFeed::default();
            for i in 0..90 {
                feed.push_row(7e6, 40.0, dt, &[0.0; 400], i % 9 >= 5);
            }
            // of five rows between two transmissions the first and the last are not used (the very first time only the last)
            let heard = feed.quiet().unwrap().listened_s() / dt;
            assert!((heard - 31.0).abs() < 1e-6, "{dt}: {heard}");
        }
    }

    /// The skirt of a strong signal is met first; its level and place are those of its top, and a weaker signal behind it is another one.
    #[test]
    fn a_strong_neighbour_with_a_skirt_is_strong_and_at_its_middle() {
        let mut q = quiet();
        let skirt = [
            (121, 5.0),
            (122, 9.0),
            (123, 20.0),
            (124, 35.0),
            (125, 20.0),
        ];
        feed(&mut q, 130, &skirt);
        let n = q.neighbour(100).unwrap();
        assert!(
            n.strong() && (n.offset_hz - 24.0 * COL).abs() < 1e-6,
            "{n:?}"
        );
        let n = q.neighbour(150).unwrap();
        assert!(
            n.strong() && (n.offset_hz + 26.0 * COL).abs() < 1e-6,
            "{n:?}"
        );
        let mut q = quiet();
        feed(
            &mut q,
            130,
            &[(120, 9.0), (121, 4.0), (122, 1.0), (123, 30.0)],
        );
        let n = q.neighbour(100).unwrap();
        assert!(
            !n.strong() && (n.offset_hz - 20.0 * COL).abs() < 1e-6,
            "{n:?}"
        );
    }

    /// T67.33d: the page test saw it once in 11 runs, a strong station shown as weak.
    #[test]
    fn a_gap_in_the_sound_does_not_make_a_strong_neighbour_weak() {
        let mut rng = cw_core::rng::Rng::from_seed(11);
        // 3 s of a station 700 Hz above the tone, keyed as in `test-cqplace`; 10 ms of it are lost, a moment after an element has begun
        let lost = 2000..2080;
        let sound: Vec<f64> = (0..24_000)
            .map(|i| {
                let t = f64::from(i) / 8000.0;
                let on = t % 0.24 < 0.18 && !lost.contains(&i);
                let tone = (std::f64::consts::TAU * 1300.0 * t).sin();
                (rng.f64() - 0.5) * 600.0 + if on { 6000.0 * tone } else { 0.0 }
            })
            .collect();
        // the rows of the engine: a Hann window of 1024 samples every 256. Only the bins around the station are calculated, the others are noise
        let noise = 384.0 * 600.0 * 600.0 / 12.0;
        let turn: Vec<(f64, f64)> = (0..1024)
            .map(|k| (std::f64::consts::TAU * f64::from(k) / 1024.0).sin_cos())
            .collect();
        let mut h = QuietHere::default();
        for row in sound.windows(1024).step_by(256) {
            let bins: Vec<f32> = (0..513)
                .map(|b| {
                    if !(110..=222).contains(&b) {
                        return noise as f32;
                    }
                    let (re, im) = row.iter().enumerate().fold((0.0, 0.0), |(re, im), (i, x)| {
                        let (sin, cos) = turn[i * b % 1024];
                        let x = x * (0.5 - 0.5 * turn[i].1);
                        (re + x * cos, im + x * sin)
                    });
                    (re * re + im * im) as f32
                })
                .collect();
            h.push_audio(&bins, false);
            if let Some(n) = h.at(600.0).and_then(|here| here.neighbour) {
                assert!(n.strong() && (n.offset_hz - 700.0).abs() < 8.0, "{n:?}");
            }
        }
        assert!(h.at(600.0).unwrap().neighbour.is_some());
    }

    #[test]
    fn one_frequency_is_followed_after_the_radio_went_there() {
        let mut q = quiet();
        feed(&mut q, 130, &[]);
        let f = F0 + 100.0 * COL;
        let h = q.at(f).unwrap();
        assert!(!h.busy && (h.quiet_s - 130.0).abs() < 1e-6 && h.neighbour.is_none());
        feed(&mut q, 2, &[(104, 30.0)]);
        assert!(q.at(f).unwrap().busy);
        assert!(!q.at(F0 + 150.0 * COL).unwrap().busy);
        feed(&mut q, 12, &[]);
        let h = q.at(f).unwrap();
        assert!(!h.busy && (h.quiet_s - 12.0).abs() < 1e-6);
        assert!(q.at(F0).is_none() && q.at(F0 - 1e6).is_none() && q.at(f64::NAN).is_none());
    }
}
