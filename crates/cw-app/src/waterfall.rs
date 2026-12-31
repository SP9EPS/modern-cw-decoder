//! The waterfall of the window. The engine's picture (`cw_engine::waterfall`) is not used for drawing any more: the window
//! keeps the spectrum rows in dB here ([`WfHistory`]) and makes the colours itself (T39.3), so that the automatic level
//! (Auto) and the contrast setting can be changed without losing the history. The frequency arithmetic (tuning, axis,
//! span) still comes from the engine. The page does the same in `web/waterfall-levels.js`.

pub use crate::waterfall_look::Style;
pub use cw_engine::waterfall::*;
use cw_lang::wf_letters::ColumnTimes;

/// First spectrum bin of the picture: column `c` is bin `FIRST_BIN + c` (as the engine's picture).
const FIRST_BIN: usize = 26;
/// Last spectrum bin of the picture.
const LAST_BIN: usize = 511;
/// The noise floor is the median of the bins up to this one, so the roll-off above 3.5 kHz does not lower it (as the engine).
const FLOOR_LAST_BIN: usize = 448;
/// Smoothing of the noise floor and of the peak, per decoder row (about 0.6 s at 31 rows/s; the engine's floor uses the same).
const LEVEL_ALPHA: f32 = 0.05;
/// Sample rate of the audio the decoder reads, Hz (the rows of the spectrum come every `ENGINE_HOP` samples; T38.16).
const SAMPLE_RATE_HZ: u64 = 8000;
/// The number of samples of one decoder row (the hop of the spectrum).
const ENGINE_HOP: u64 = 256;
/// A decoder row begins this long before its centre, which is the time it comes with, seconds.
pub const HALF_ROW_S: f64 = COLUMN_S / 2.0;
/// The slowest and the fastest speed of the picture, columns (rows) per second (the setting, T38.16). The fastest is 31: nearly
/// every decoder row (31.25 a second); the vertical picture is only about 100 points high, so 8 rows a second moved it just
/// 3.5 points a second (T39.64, `docs/results/t3964-waterfall-pion.md`).
pub const SPEED_MIN: u32 = 1;
pub const SPEED_MAX: u32 = 31;
/// The peak of a row is the bin this far up the sorted row: 0.99 is the loudest 1 % of the bins.
const PEAK_FRACTION: f64 = 0.99;
/// Columns whose numbers, times and levels are remembered for the past (FUNC8.5): as many as blocks of the kept sound, so that the slowest and the
/// fastest speed reach as far back as the sound does.
pub const LOG: u64 = cw_engine::zoom::SOUND_BLOCKS as u64;
/// Manual range: the dark end sits this far under the noise floor, dB (as the engine's picture).
const MANUAL_MARGIN_DB: f32 = 5.0;
/// Auto range: the dark end sits this far under the noise floor, dB.
pub const AUTO_FLOOR_MARGIN_DB: f32 = 3.0;
/// Auto range: the top of the scale sits this far over the peak, dB. Signals above it are the top colour, never white.
pub const AUTO_HEADROOM_DB: f32 = 3.0;
/// Auto range: the narrowest natural span, dB. A quiet band is not stretched to full contrast, so its noise stays dark.
pub const AUTO_MIN_SPAN_DB: f32 = 24.0;
/// Auto range: the span allowed with the contrast setting (dB). With Auto on, the setting is an offset: the span moves by
/// how far the setting is from its default (`DEFAULT_RANGE_DB`).
const AUTO_SPAN_LIMITS_DB: (f32, f32) = (12.0, 90.0);

/// The index of a level `v` (`0..=1`, outside clamped, not finite: 0) in the 256 entries of a colour scale.
pub fn level_index(v: f32) -> usize {
    if v.is_finite() {
        (v.clamp(0.0, 1.0) * 255.0).round() as usize
    } else {
        0
    }
}

impl Style {
    /// The colours of all the levels in a row that is `age_frac` old: the picture of a zoomed view has many more cells than colours.
    pub fn faded(&self, age_frac: f32) -> [[u8; 4]; 256] {
        let f = age_frac.clamp(0.0, 1.0) * self.fade;
        // (a level is never negative, so half is added in place of `round`, which is slow here)
        let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * f + 0.5) as u8;
        self.lut.map(|c| {
            [
                mix(c[0], self.bg[0]),
                mix(c[1], self.bg[1]),
                mix(c[2], self.bg[2]),
                255,
            ]
        })
    }
}

/// The colour of one cell: the scale of the look at `unit`, faded towards the ground by `age_frac` (0 the newest, 1 the
/// oldest; the mockup's `min(1, a / n) * fade`). With no fade the colour is the scale's own.
fn cell_rgba(style: &Style, unit: f32, age_frac: f32) -> [u8; 4] {
    let c = style.lut[level_index(unit)];
    let f = age_frac.clamp(0.0, 1.0) * style.fade;
    if f <= 0.0 {
        return [c[0], c[1], c[2], 255];
    }
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * f).round() as u8;
    [
        mix(c[0], style.bg[0]),
        mix(c[1], style.bg[1]),
        mix(c[2], style.bg[2]),
        255,
    ]
}

/// Where a level `db` lies on the scale that starts at `lo` and is `span` dB wide, `0..=1` (not finite: 0).
pub fn unit_of(db: f32, lo: f32, span: f32) -> f32 {
    let v = (db - lo) / span;
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The scale of one row as `(dark end, span)` in dB, from the row's smoothed noise floor and peak and the contrast setting.
/// Manual: the picture of the engine (dark end 5 dB under the floor, the setting is the span). Auto: from 3 dB under the
/// floor up to 3 dB over the peak, at least 24 dB wide; the setting moves that span by how far it is from its default.
#[cfg(test)]
pub fn scale_of(floor_db: f32, peak_db: f32, range_db: f32, auto: bool) -> (f32, f32) {
    scale_of_active(floor_db, peak_db, floor_db, range_db, auto)
}

/// [`scale_of`] with the floor of the active part of the band (T39.65): the manual scale takes `floor_db` (the whole band, the
/// engine's picture), the auto scale takes `active_db`, so the noise of a narrow filter is dark and not the top of the scale.
pub fn scale_of_active(
    floor_db: f32,
    peak_db: f32,
    active_db: f32,
    range_db: f32,
    auto: bool,
) -> (f32, f32) {
    if !auto {
        return (floor_db - MANUAL_MARGIN_DB, range_db);
    }
    let lo = active_db - AUTO_FLOOR_MARGIN_DB;
    let natural = (peak_db + AUTO_HEADROOM_DB - lo).max(AUTO_MIN_SPAN_DB);
    let span = natural + (range_db - DEFAULT_RANGE_DB);
    (lo, span.clamp(AUTO_SPAN_LIMITS_DB.0, AUTO_SPAN_LIMITS_DB.1))
}

/// A column whose loudest bins lie under this is digital silence, dB (nothing at all is -120).
const NO_SOUND_DB: f32 = -119.0;

/// The noise floor and the peak of one row of dB values: the median of the bins up to the floor limit, and the bin
/// `PEAK_FRACTION` up the sorted row.
pub fn row_levels(db: &[f32]) -> (f32, f32) {
    if db.is_empty() {
        return (0.0, 0.0);
    }
    let floor_n = (FLOOR_LAST_BIN + 1 - FIRST_BIN).min(db.len());
    let mut floor_bins = db[..floor_n].to_vec();
    floor_bins.sort_by(f32::total_cmp);
    let floor = floor_bins[floor_bins.len() / 2];
    let mut all = db.to_vec();
    all.sort_by(f32::total_cmp);
    let at = ((all.len() - 1) as f64 * PEAK_FRACTION) as usize;
    (floor, all[at])
}

/// The noise tracker of a bin rises this fast per decoder row (slowly: the keying does not lift it, T39.65).
const NOISE_UP: f32 = 0.01;
/// The noise tracker of a bin falls this fast per decoder row (T39.65).
const NOISE_DOWN: f32 = 0.05;
/// The bins of the active part of the band are less than this far under the loud end of the band's noise, dB (T39.65).
pub const ACTIVE_WINDOW_DB: f32 = 20.0;
/// The loud end of the band's noise is this far up the sorted noise estimates (T39.65).
const ACTIVE_REF_FRACTION: f64 = 0.95;
/// Fewer active bins than this: the band has no clear active part and the floor of the whole band is used (T39.65).
const ACTIVE_MIN_BINS: usize = 8;

/// Moves the noise estimate of every bin towards the row `db` (T39.65): a fall follows quickly, a rise slowly, so a keyed signal
/// does not lift the estimate and it is the level of the noise at that frequency. A column of `count` decoder rows applies the
/// step `count` times; with `fresh` the estimate is set to the row.
pub fn track_noise(noise: &mut [f32], db: &[f32], count: u32, fresh: bool) {
    let up = 1.0 - (1.0 - NOISE_UP).powi(count as i32);
    let down = 1.0 - (1.0 - NOISE_DOWN).powi(count as i32);
    for (n, &x) in noise.iter_mut().zip(db) {
        if fresh {
            *n = x;
        } else {
            *n += (if x < *n { down } else { up }) * (x - *n);
        }
    }
}

/// The noise floor of the active part of the band, dB (T39.65): the median of the row `db` over the bins (up to the floor limit)
/// whose noise estimate is less than [`ACTIVE_WINDOW_DB`] under the loud end of the estimates (95 % up the sorted ones). Audio
/// from a narrow filter has most of its band empty: there the plain median is the level of the empty part and the noise inside
/// the filter would fill the scale. A band that is noise everywhere is active everywhere and the result is the plain median.
/// Fewer than 8 active bins: the plain median.
pub fn active_floor(db: &[f32], noise: &[f32]) -> f32 {
    let n = (FLOOR_LAST_BIN + 1 - FIRST_BIN)
        .min(db.len())
        .min(noise.len());
    if n == 0 {
        return 0.0;
    }
    let mut sorted = noise[..n].to_vec();
    sorted.sort_by(f32::total_cmp);
    let reference = sorted[((n - 1) as f64 * ACTIVE_REF_FRACTION) as usize];
    let mut pool: Vec<f32> = (0..n)
        .filter(|&i| noise[i] > reference - ACTIVE_WINDOW_DB)
        .map(|i| db[i])
        .collect();
    if pool.len() < ACTIVE_MIN_BINS {
        pool = db[..n].to_vec();
    }
    pool.sort_by(f32::total_cmp);
    pool[pool.len() / 2]
}

/// A column of the picture that is being made.
#[derive(Clone, Debug)]
struct Pending {
    group: u64,
    /// The loudest value of each bin so far (linear power).
    bins: Vec<f32>,
    /// The number of its decoder rows so far.
    count: u32,
    /// When it began, stream seconds.
    start_s: f64,
    /// The number of its newest decoder row ([`WfHistory::row_no`]).
    no: u64,
}

/// A column of the picture, for the finer one of a zoomed view (FUNC8, `crate::wf_zoom`).
#[derive(Clone, Copy, Debug)]
pub struct Column<'a> {
    /// Its number, counted from 1 since the history began.
    pub seq: u64,
    /// The number of its newest decoder row ([`WfHistory::row_no`]) and how many it has.
    pub no: u64,
    pub rows: u32,
    /// Its levels, dB, and the smoothed floor, peak and floor of the active part.
    pub db: &'a [f32],
    pub levels: (f32, f32, f32),
    /// Whether `db` is there: false for a column of a stopped picture that is not made yet, or cannot be.
    pub made: bool,
}

/// What is remembered of a column once it has left the picture: enough to make it anew from the kept sound.
#[derive(Clone, Copy, Debug)]
struct Logged {
    /// The number of its newest decoder row and how many it has.
    no: u64,
    rows: u32,
    /// When it began, stream seconds; NaN when that belongs to no stream time any more.
    start_s: f64,
    /// The smoothed levels it was drawn with.
    levels: (f32, f32, f32),
}

/// Whether the levels of a column of a stopped picture are there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Levels {
    #[default]
    Made,
    /// Still to be made from the kept sound.
    Missing,
    /// Its sound is gone.
    Gone,
}

/// The spectrum rows of the window in dB, with the smoothed noise floor and peak of each row, and the picture made from
/// them. The history is kept in dB, so a change of Auto or of the contrast draws all the rows again.
#[derive(Clone, Debug)]
pub struct WfHistory {
    /// `ROWS * COLS` dB values, a ring of rows.
    db: Vec<f32>,
    /// The smoothed (floor, peak, floor of the active part) of each row, dB.
    levels: Vec<(f32, f32, f32)>,
    /// The noise estimate of each bin, dB (T39.65).
    noise_db: Vec<f32>,
    /// The smoothed floor of the active part of the band, dB (T39.65).
    active_db: f32,
    /// Index of the row written next.
    head: usize,
    /// Rows written so far, at most `ROWS`.
    rows: usize,
    floor_db: f32,
    peak_db: f32,
    primed: bool,
    /// Counts the rows pushed, so the drawing code knows when to refresh the texture.
    version: u64,
    /// Columns per second of the horizontal picture (T38.16); 0 when every decoder row is a column.
    rows_per_s: u32,
    /// Decoder rows received so far (their index gives the column they belong to at a speed).
    engine_rows: u64,
    /// The column being made at a speed.
    pending: Option<Pending>,
    /// When each column of the picture began (FUNC6.2): the letters find their place by it.
    times: ColumnTimes,
    /// The number that the sound of the next decoder row has (`cw_engine::zoom::Sound::push`); 0 without sound.
    pub row_no: u64,
    /// The number of the newest decoder row of each column and how many it has.
    row_nos: Vec<(u64, u32)>,
    /// The newest decoder row in dB (`COLS` bins): the edge flash reads it, whatever the speed (UX38-2, D-1).
    now_db: Vec<f32>,
    /// The columns as far back as the sound goes, a ring by their numbers (FUNC8.5); empty until the first column and in a stopped picture.
    log: Vec<Logged>,
    /// For each row of the ring whether its levels are there; only a stopped picture has rows without.
    state: Vec<Levels>,
    /// A stopped picture: made of remembered columns, not of rows that come.
    stopped: bool,
    /// A stopped picture: the length of its newest column and the mean of its columns, seconds.
    lengths_s: Option<(f64, f64)>,
}

impl Default for WfHistory {
    fn default() -> Self {
        WfHistory {
            db: vec![0.0; ROWS * COLS],
            levels: vec![(0.0, 0.0, 0.0); ROWS],
            noise_db: vec![0.0; COLS],
            active_db: 0.0,
            head: 0,
            rows: 0,
            floor_db: 0.0,
            peak_db: 0.0,
            primed: false,
            version: 0,
            rows_per_s: 0,
            engine_rows: 0,
            pending: None,
            times: ColumnTimes::new(ROWS),
            row_no: 0,
            row_nos: vec![(0, 0); ROWS],
            now_db: Vec::new(),
            log: Vec::new(),
            state: vec![Levels::Made; ROWS],
            stopped: false,
            lengths_s: None,
        }
    }
}

impl WfHistory {
    /// Adds one spectrum row (513 linear power bins) whose middle is at the stream time `time_s`; a shorter row is ignored. At a
    /// speed (T38.16) the rows of one column are merged: the loudest value of each bin, so a short key-down is not lost; the
    /// column is written when the next one starts.
    pub fn push_row(&mut self, power: &[f32], time_s: f64) {
        if power.len() <= LAST_BIN {
            return;
        }
        let bins = &power[FIRST_BIN..=LAST_BIN];
        self.now_db.clear();
        self.now_db
            .extend(bins.iter().map(|&p| 10.0 * (p.max(0.0) + 1e-12).log10()));
        let start_s = time_s - HALF_ROW_S;
        let n = self.engine_rows;
        self.engine_rows += 1;
        if self.rows_per_s == 0 {
            self.write_column(bins, (self.row_no, 1), start_s);
            return;
        }
        let group = speed_group(n, self.rows_per_s);
        if let Some(col) = self.pending.as_mut().filter(|col| col.group == group) {
            for (a, &p) in col.bins.iter_mut().zip(bins) {
                if p > *a {
                    *a = p;
                }
            }
            col.count += 1;
            col.no = self.row_no;
        } else {
            self.finish_column();
            self.pending = Some(Pending {
                group,
                bins: bins.to_vec(),
                count: 1,
                start_s,
                no: self.row_no,
            });
        }
    }

    /// Writes the column being made, if there is one.
    fn finish_column(&mut self) {
        if let Some(col) = self.pending.take() {
            self.write_column(&col.bins, (col.no, col.count), col.start_s);
        }
    }

    /// An empty history at the speed of the setting (T38.16).
    pub fn with_speed(rows_per_s: u32) -> Self {
        let mut h = Self::default();
        h.set_rows_per_s(rows_per_s);
        h
    }

    /// Sets the speed of the horizontal picture in columns per second (T38.16, `SPEED_MIN` to `SPEED_MAX`; 0 for every
    /// decoder row). The column being made is written first, so the two speeds are not mixed in one column.
    pub fn set_rows_per_s(&mut self, rows_per_s: u32) {
        let r = if rows_per_s == 0 {
            0
        } else {
            rows_per_s.clamp(SPEED_MIN, SPEED_MAX)
        };
        if r == self.rows_per_s {
            return;
        }
        self.finish_column();
        self.rows_per_s = r;
    }

    /// Seconds of one column at the speed (T38.16): the time scale follows it.
    pub fn column_s(&self) -> f64 {
        if let Some((_, mean)) = self.lengths_s {
            // a stopped picture keeps the columns it has: its time scale goes by them, not by the speed of the setting now
            mean
        } else if self.rows_per_s == 0 {
            COLUMN_S
        } else {
            1.0 / f64::from(self.rows_per_s)
        }
    }

    /// The place of the stream time `t_s` on the horizontal picture, in columns from its left edge (the right edge is `ROWS`, a moment
    /// that has left the picture is negative; FUNC6.2). `None` for a moment that is forgotten or was never on it.
    pub fn place_of(&self, t_s: f64) -> Option<f64> {
        let newest = self.lengths_s.map_or_else(|| self.column_s(), |l| l.0);
        self.times.x_of(t_s, newest)
    }

    /// The stream time at the left edge of the picture; `None` without columns.
    pub fn begins_s(&self) -> Option<f64> {
        self.times.first_s()
    }

    /// The columns stay on the picture but belong to no stream time any more: the time of the session starts again.
    pub fn forget_times(&mut self) {
        self.finish_column();
        self.times.forget();
        for c in &mut self.log {
            c.start_s = f64::NAN;
        }
    }

    /// Writes one column of `bins` (linear power) made of `count` decoder rows up to the row `no`, which began at `start_s`, into the history.
    fn write_column(&mut self, bins: &[f32], (no, count): (u64, u32), start_s: f64) {
        let db: Vec<f32> = bins
            .iter()
            .map(|&p| 10.0 * (p.max(0.0) + 1e-12).log10())
            .collect();
        let (floor, peak) = row_levels(&db);
        // a column without any sound (the silence of a receiver that was away, T44.41) tells nothing of the noise: the scale stays, or the sound that
        // comes next is a bright line through the whole picture
        let silent = self.primed && peak < NO_SOUND_DB;
        if !silent {
            track_noise(&mut self.noise_db, &db, count, !self.primed);
        }
        let active = active_floor(&db, &self.noise_db);
        let alpha = if silent { 0.0 } else { level_alpha(count) };
        if self.primed {
            self.floor_db += alpha * (floor - self.floor_db);
            self.peak_db += alpha * (peak - self.peak_db);
            self.active_db += alpha * (active - self.active_db);
        } else {
            self.floor_db = floor;
            self.peak_db = peak;
            self.active_db = active;
            self.primed = true;
        }
        let at = self.head;
        self.db[at * COLS..(at + 1) * COLS].copy_from_slice(&db);
        self.levels[at] = (self.floor_db, self.peak_db, self.active_db);
        self.row_nos[at] = (no, count);
        self.head = (at + 1) % ROWS;
        self.rows = (self.rows + 1).min(ROWS);
        self.times.push(start_s);
        self.version += 1;
        if self.log.is_empty() {
            let none = Logged {
                no: 0,
                rows: 0,
                start_s: f64::NAN,
                levels: (0.0, 0.0, 0.0),
            };
            self.log = vec![none; LOG as usize];
        }
        self.log[(self.version % LOG) as usize] = Logged {
            no,
            rows: count,
            start_s,
            levels: self.levels[at],
        };
    }

    /// What is remembered of the column number `seq`.
    fn logged(&self, seq: u64) -> Option<&Logged> {
        (seq > 0 && seq <= self.version && self.version - seq < LOG)
            .then(|| self.log.get((seq % LOG) as usize))
            .flatten()
    }

    /// The row of the ring in which the column number `seq` stands, if the picture has it.
    fn slot(&self, seq: u64) -> Option<usize> {
        let age = self.version.checked_sub(seq)?;
        (seq > 0 && age < self.rows as u64).then(|| (self.head + ROWS - 1 - age as usize) % ROWS)
    }

    /// The number of the newest sound row of the column number `seq`; `None` when it is forgotten.
    pub fn row_of(&self, seq: u64) -> Option<u64> {
        self.logged(seq).map(|c| c.no)
    }

    /// The stream time at which the column number `seq` ends, seconds; `None` when it is forgotten or belongs to no stream time.
    pub fn ends_s(&self, seq: u64) -> Option<f64> {
        let c = self.logged(seq)?;
        let end = c.start_s + f64::from(c.rows) * COLUMN_S;
        end.is_finite().then_some(end)
    }

    /// The oldest column that a stopped picture can end with (FUNC8.5): the one that leaves the picture full of columns that can still be made
    /// (`kept`: whether the sound of so many rows up to a row is there), where `across` columns are seen. `None` when less than a picture can be
    /// made: the picture stays where it is.
    pub fn oldest_end(&self, across: usize, kept: impl Fn(u64, u32) -> bool) -> Option<u64> {
        let mut oldest = None;
        let mut seq = self.version;
        while let Some(c) = self.logged(seq) {
            if !kept(c.no, c.rows) {
                break;
            }
            oldest = Some(seq);
            seq -= 1;
        }
        let end = oldest? + across.clamp(1, ROWS) as u64 - 1;
        (end <= self.version).then_some(end)
    }

    /// Bytes of what going back in time added to a live picture: the log of the columns and the marks of the rows.
    #[cfg(test)]
    pub(crate) fn added_bytes(&self) -> usize {
        self.log.capacity() * std::mem::size_of::<Logged>() + self.state.capacity()
    }

    /// Bytes of one picture.
    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        use std::mem::size_of_val;
        std::mem::size_of::<WfHistory>()
            + size_of_val(&self.db[..])
            + size_of_val(&self.levels[..])
            + size_of_val(&self.noise_db[..])
            + size_of_val(&self.row_nos[..])
            + size_of_val(&self.now_db[..])
            + size_of_val(&self.state[..])
            + ROWS * std::mem::size_of::<f64>() // the times of the columns
    }

    /// The stopped picture whose newest column is the number `end` (FUNC8.5): the columns that are still in this picture or in the stopped picture
    /// `before` are copied, the others are to be made ([`WfHistory::make`]). Its numbers, times and levels are those that were remembered.
    pub fn stopped_at(&self, end: u64, before: Option<&WfHistory>) -> WfHistory {
        let end = end.min(self.version);
        let mut p = WfHistory {
            stopped: true,
            rows_per_s: self.rows_per_s,
            ..WfHistory::default()
        };
        let first = (end + 1).saturating_sub(ROWS as u64).max(1);
        let first = (first..=end)
            .find(|&s| self.logged(s).is_some())
            .unwrap_or(end + 1);
        let (mut n, mut sum_rows) = (0, 0u64);
        let mut starts = Vec::with_capacity(ROWS);
        for seq in first..=end {
            let Some(c) = self.logged(seq) else {
                continue;
            };
            let from = self.slot(seq).map(|at| (self, at)).or_else(|| {
                let b = before?;
                let at = b.slot(seq)?;
                (b.state[at] == Levels::Made).then_some((b, at))
            });
            match from {
                Some((h, at)) => {
                    p.db[n * COLS..(n + 1) * COLS]
                        .copy_from_slice(&h.db[at * COLS..(at + 1) * COLS]);
                }
                None => p.state[n] = Levels::Missing,
            }
            p.levels[n] = c.levels;
            p.row_nos[n] = (c.no, c.rows);
            sum_rows += u64::from(c.rows);
            starts.push(c.start_s);
            n += 1;
        }
        // columns before a new beginning of the time belong to none: only the newest run has its times
        let known = starts
            .iter()
            .rposition(|t| !t.is_finite())
            .map_or(0, |i| i + 1);
        for &t in &starts[known..] {
            p.times.push(t);
        }
        p.lengths_s = (n > 0).then(|| {
            let newest = f64::from(p.row_nos[n - 1].1) * COLUMN_S;
            (newest, sum_rows as f64 / n as f64 * COLUMN_S)
        });
        p.head = n % ROWS;
        p.rows = n;
        p.version = end;
        p
    }

    /// Whether no column of the picture is still to be made.
    pub fn whole(&self) -> bool {
        !self.state.contains(&Levels::Missing)
    }

    /// Makes the missing columns of a stopped picture, the newest first: `make` puts the levels of the loudest of so many rows up to a row into its
    /// buffer, or says that their sound is gone; `enough` is asked before each column. True while columns are still missing.
    pub fn make(
        &mut self,
        mut make: impl FnMut(u64, u32, &mut [f32]) -> bool,
        mut enough: impl FnMut() -> bool,
    ) -> bool {
        if !self.stopped {
            return false;
        }
        for age in 0..self.rows {
            let at = (self.head + ROWS - 1 - age) % ROWS;
            if self.state[at] != Levels::Missing {
                continue;
            }
            if enough() {
                return true;
            }
            let (no, rows) = self.row_nos[at];
            let made = make(no, rows, &mut self.db[at * COLS..(at + 1) * COLS]);
            self.state[at] = if made { Levels::Made } else { Levels::Gone };
        }
        false
    }

    /// Number of rows pushed so far (the version of the picture).
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The number of columns the picture has, at most [`ROWS`].
    pub fn columns(&self) -> usize {
        self.rows
    }

    /// The column `age` (0 the newest); `None` past the oldest.
    pub fn column(&self, age: usize) -> Option<Column<'_>> {
        if age >= self.rows {
            return None;
        }
        let at = (self.head + ROWS - 1 - age) % ROWS;
        let (no, rows) = self.row_nos[at];
        Some(Column {
            seq: self.version - age as u64,
            no,
            rows,
            db: &self.db[at * COLS..(at + 1) * COLS],
            levels: self.levels[at],
            made: self.state[at] == Levels::Made,
        })
    }

    /// The picture turned for the horizontal view (T39.2): `ROWS` columns of time, the newest at the right edge, and `COLS`
    /// rows of frequency, the lowest at the top; `(width, height, RGBA)`. The colours are those of [`WfHistory::rgba`].
    pub fn rgba_horizontal(
        &self,
        range_db: f32,
        auto: bool,
        style: &Style,
    ) -> (usize, usize, Vec<u8>) {
        // the history not yet written is the ground of the look (T39.26, as the page), not black
        let ground = [style.bg[0], style.bg[1], style.bg[2], 255];
        let mut out = ground.repeat(ROWS * COLS);
        for age in 0..self.rows {
            let x = ROWS - 1 - age;
            let src = (self.head + ROWS - 1 - age) % ROWS;
            if self.state[src] != Levels::Made {
                continue;
            }
            let (floor, peak, active) = self.levels[src];
            let (lo, span) = scale_of_active(floor, peak, active, range_db, auto);
            let age_frac = age as f32 / ROWS as f32;
            for (c, &d) in self.db[src * COLS..(src + 1) * COLS].iter().enumerate() {
                let o = (c * ROWS + x) * 4;
                out[o..o + 4].copy_from_slice(&cell_rgba(style, unit_of(d, lo, span), age_frac));
            }
        }
        (ROWS, COLS, out)
    }

    /// The picture as `(width, height, RGBA)`: the newest row on top; rows not yet written have the ground colour of the look
    /// (T39.26). `range_db` is the contrast setting and `auto` the Auto switch (see [`scale_of`]).
    pub fn rgba(&self, range_db: f32, auto: bool, style: &Style) -> (usize, usize, Vec<u8>) {
        let mut out = Vec::with_capacity(ROWS * COLS * 4);
        let ground = [style.bg[0], style.bg[1], style.bg[2], 255];
        for r in 0..ROWS {
            if r >= self.rows || self.state[(self.head + ROWS - 1 - r) % ROWS] != Levels::Made {
                for _ in 0..COLS {
                    out.extend_from_slice(&ground);
                }
                continue;
            }
            let src = (self.head + ROWS - 1 - r) % ROWS;
            let (floor, peak, active) = self.levels[src];
            let (lo, span) = scale_of_active(floor, peak, active, range_db, auto);
            let age_frac = r as f32 / ROWS as f32;
            for &d in &self.db[src * COLS..(src + 1) * COLS] {
                out.extend_from_slice(&cell_rgba(style, unit_of(d, lo, span), age_frac));
            }
        }
        (COLS, ROWS, out)
    }

    /// The level `0..=1` of the newest decoder row at bin column `col` (`0..COLS`) on the scale of the look (UX38-2, D-1: the
    /// edge flash blinks with the keying). It reads the row as it came from the decoder, not the column of the picture, so
    /// the speed of the picture does not change it. The scale is the smoothed one of the picture. Outside: 0.
    pub fn level_now(&self, col: usize, range_db: f32, auto: bool) -> f32 {
        if col >= COLS || self.now_db.len() != COLS {
            return 0.0;
        }
        let (floor, peak, active) = if self.primed {
            (self.floor_db, self.peak_db, self.active_db)
        } else {
            let (f, p) = row_levels(&self.now_db);
            (f, p, active_floor(&self.now_db, &self.now_db))
        };
        let (lo, span) = scale_of_active(floor, peak, active, range_db, auto);
        unit_of(self.now_db[col], lo, span)
    }

    /// Forgets the newest decoder row (CR38-6): a clear, or the end of a session or file, takes the edge flash away.
    pub fn clear_now(&mut self) {
        self.now_db.clear();
    }

    /// The levels `0..=1` of the row `age` (0 the newest) sampled at `n` points across the part `from..to` of the whole
    /// picture (fractions), for the ridge look (T39.22). A row not yet written gives zeros.
    pub fn units_row(
        &self,
        age: usize,
        range_db: f32,
        auto: bool,
        n: usize,
        from: f32,
        to: f32,
    ) -> Vec<f32> {
        if age >= self.rows || n == 0 {
            return vec![0.0; n];
        }
        let src = (self.head + ROWS - 1 - age) % ROWS;
        if self.state[src] != Levels::Made {
            return vec![0.0; n];
        }
        let (floor, peak, active) = self.levels[src];
        let (lo, span) = scale_of_active(floor, peak, active, range_db, auto);
        let row = &self.db[src * COLS..(src + 1) * COLS];
        (0..n)
            .map(|i| {
                let u = if n > 1 {
                    i as f32 / (n - 1) as f32
                } else {
                    0.0
                };
                let p = (from + (to - from) * u).clamp(0.0, 1.0) * (COLS - 1) as f32;
                let j = (p.floor() as usize).min(COLS - 1);
                let k = (j + 1).min(COLS - 1);
                let f = p - j as f32;
                unit_of(row[j] * (1.0 - f) + row[k] * f, lo, span)
            })
            .collect()
    }
}

/// The glow of a picture (T39.22, the mockup's `blur(5px) brightness(1.25)` in the page): a box blur of the colours, lifted by
/// a quarter, as opaque RGBA of the same size. The window draws it over the picture at half strength.
pub fn bloom_rgba(w: usize, h: usize, rgba: &[u8]) -> Vec<u8> {
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return vec![0; w * h * 4];
    }
    let mut px: Vec<[u32; 3]> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .take(w * h)
        .map(|p| [u32::from(p[0]), u32::from(p[1]), u32::from(p[2])])
        .collect();
    px = blur_axis(&px, w, h, true);
    px = blur_axis(&px, w, h, false);
    let mut out = Vec::with_capacity(w * h * 4);
    for c in px {
        for v in c {
            out.push((v * 5 / 4).min(255) as u8);
        }
        out.push(255);
    }
    out
}

/// One pass of a box blur of radius `BLOOM_RADIUS` along the rows (`horizontal`) or the columns, with the edges clamped
/// (the average of the cells that exist). A sliding sum: the cost does not grow with the radius.
fn blur_axis(src: &[[u32; 3]], w: usize, h: usize, horizontal: bool) -> Vec<[u32; 3]> {
    const BLOOM_RADIUS: usize = 4;
    let mut out = vec![[0u32; 3]; w * h];
    let (lines, len, along) = if horizontal { (h, w, 1) } else { (w, h, w) };
    for line in 0..lines {
        let base = line * if horizontal { w } else { 1 };
        let idx = |i: usize| base + i * along;
        let mut sum = [0u32; 3];
        let mut cnt = 0u32;
        for k in 0..=BLOOM_RADIUS.min(len - 1) {
            for (s, v) in sum.iter_mut().zip(src[idx(k)]) {
                *s += v;
            }
            cnt += 1;
        }
        for i in 0..len {
            let avg = sum.map(|s| s / cnt.max(1));
            out[idx(i)] = avg;
            if i + BLOOM_RADIUS + 1 < len {
                for (s, v) in sum.iter_mut().zip(src[idx(i + BLOOM_RADIUS + 1)]) {
                    *s += v;
                }
                cnt += 1;
            }
            if i >= BLOOM_RADIUS {
                for (s, v) in sum.iter_mut().zip(src[idx(i - BLOOM_RADIUS)]) {
                    *s -= v;
                }
                cnt -= 1;
            }
        }
    }
    out
}

/// Seconds of one column of the horizontal picture: one spectrum row, 256 samples at 8 kHz (31.25 rows a second).
pub const COLUMN_S: f64 = 256.0 / 8000.0;

/// The column of decoder row `n` at `rows_per_s` columns per second (T38.16): the rows of one column share the number, so
/// a column is made of the decoder rows from `k * 31.25 / rows_per_s` on (integer arithmetic, the same in the page).
pub fn speed_group(n: u64, rows_per_s: u32) -> u64 {
    n * u64::from(rows_per_s) * ENGINE_HOP / SAMPLE_RATE_HZ
}

/// The smoothing of the levels for a column of `count` decoder rows: the time constant of one row, applied `count` times
/// (T38.16), so the Auto level follows the signal in the same seconds at any speed.
fn level_alpha(count: u32) -> f32 {
    if count <= 1 {
        LEVEL_ALPHA
    } else {
        1.0 - (1.0 - LEVEL_ALPHA).powi(count as i32)
    }
}

/// The ticks of the time scale of the horizontal picture (T39.16): every `step_s` seconds back from the newest column, as
/// `(seconds back, distance from the right edge as a fraction of the picture width)`. The picture holds `columns` columns
/// of `column_s` seconds each; a tick past its start is not given.
pub fn time_ticks(columns: usize, column_s: f64, step_s: u32) -> Vec<(u32, f32)> {
    let total = columns as f64 * column_s;
    let mut out = Vec::new();
    let mut s = step_s;
    while step_s > 0 && f64::from(s) < total {
        out.push((s, (f64::from(s) / total) as f32));
        s += step_s;
    }
    out
}

/// The steps of the time scale of the horizontal view, seconds, from the finest (UX38-3).
pub const TIME_STEPS_S: [u32; 6] = [2, 5, 10, 15, 30, 60];
/// The smallest space between two labels of the time scale, points (UX38-3).
pub const TIME_LABEL_GAP: f32 = 16.0;

/// The step of the time scale (UX38-3): the finest of `TIME_STEPS_S` at which two neighbouring ticks stand at least the width
/// of the longest label plus `TIME_LABEL_GAP` apart. `width` is the width of the picture, points; `label_w(secs)` the width of
/// the label of a tick of `secs` (their digits are equally wide, so the longest is the one of the largest tick). The longest step
/// when none fits.
pub fn time_step_s(columns: usize, column_s: f64, width: f32, label_w: impl Fn(u32) -> f32) -> u32 {
    let total = columns as f64 * column_s;
    for step in TIME_STEPS_S {
        let ticks = time_ticks(columns, column_s, step);
        let Some(&(longest, _)) = ticks.last() else {
            continue;
        };
        let spacing = (f64::from(step) / total) as f32 * width;
        if spacing >= label_w(longest) + TIME_LABEL_GAP {
            return step;
        }
    }
    TIME_STEPS_S[TIME_STEPS_S.len() - 1]
}

/// Places the labels of a horizontal view beside their tones (T39.32). `anchors` are the heights of the tones, in any
/// order; the result gives, for each one, the height of its label, or `None` when the label is left out. A label stays
/// within `gap / 2` of its own tone (half a label's height); where two tones are closer than `gap`, the label of the
/// higher one moves down by the least that keeps the labels apart, and a label that would have to move further is
/// left out (the caller counts them). So a label never stands at another tone's height.
pub fn place_labels(anchors: &[f32], gap: f32) -> Vec<Option<f32>> {
    let mut order: Vec<usize> = (0..anchors.len()).collect();
    order.sort_by(|&a, &b| anchors[a].total_cmp(&anchors[b]));
    let mut out = vec![None; anchors.len()];
    let mut last = f32::NEG_INFINITY;
    for i in order {
        let y = anchors[i].max(last + gap);
        if y - anchors[i] <= gap / 2.0 + 1e-3 {
            out[i] = Some(y);
            last = y;
        }
    }
    out
}

/// What the vertical view shows of one label along its top edge (S-1; the view itself uses the floors of `cw_lang::wf_label`, M66, T66.4;
/// the one-floor form stays for the tests of the rule).
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopLabel {
    /// The full text, as the program writes it (`CQ`, the frequency and the tempo).
    Full,
    /// The short form: the frequency alone, where the full text would touch a label placed before it.
    Short,
    /// Left out; the caller counts it in the "+N" at the right end of the top edge.
    Hidden,
}

/// A horizontal interval `[left, right]` of a label on the top edge, points (S-1).
pub type LabelSpan = (f32, f32);

/// The spans of one label along the frequency axis: its full text and, when it has one, its short form (S-1).
pub type LabelSpans = (LabelSpan, Option<LabelSpan>);

/// Places the labels along the top edge of the vertical view (S-1). Each item is the horizontal interval `[left, right]`
/// (points) of the full text of a label and, when it has one, of its short form. In the order given, a label takes its
/// full text where it stays `gap` clear of the labels placed before it, else its short form, else it is hidden; so the
/// labels of close tones never print over each other, and no more is counted than does not fit.
#[cfg(test)]
pub fn place_top_labels(items: &[LabelSpans], gap: f32) -> Vec<TopLabel> {
    let clear = |a: (f32, f32), placed: &[(f32, f32)]| {
        placed.iter().all(|p| a.0 >= p.1 + gap || p.0 >= a.1 + gap)
    };
    let mut placed: Vec<(f32, f32)> = Vec::new();
    items
        .iter()
        .map(|&(full, short)| {
            if clear(full, &placed) {
                placed.push(full);
                return TopLabel::Full;
            }
            match short {
                Some(s) if clear(s, &placed) => {
                    placed.push(s);
                    TopLabel::Short
                }
                _ => TopLabel::Hidden,
            }
        })
        .collect()
}

/// An `egui` image from RGBA bytes (`w * h * 4`). With `amber` (the night palette) the picture is redrawn in that
/// one colour: the brightness of each pixel (see [`amber_rgba`]) sets how much of it is shown, so no blue light
/// is left in the image.
pub fn color_image(
    w: usize,
    h: usize,
    rgba: &[u8],
    amber: Option<egui::Color32>,
) -> egui::ColorImage {
    match amber {
        Some(c) => egui::ColorImage::from_rgba_unmultiplied(
            [w, h],
            &amber_rgba(rgba, [c.r(), c.g(), c.b()]),
        ),
        None => egui::ColorImage::from_rgba_unmultiplied([w, h], rgba),
    }
}

/// The brightness of a grey level in the night picture (T39.17): a power curve with exponent 0.7, so that a weak signal is
/// lifted above the dark noise and does not end up darker than the text (the page does the same: `nightLift`).
pub fn night_lift(level: u32) -> u32 {
    ((level.min(255) as f32 / 255.0).powf(0.7) * 255.0).round() as u32
}

/// The picture in amber: every pixel becomes `amber` scaled by the brightness of the pixel (the weights 299, 587,
/// 114 of the grey conversion); black stays black. The page (`web/waterfall.js`) does the same.
pub fn amber_rgba(rgba: &[u8], amber: [u8; 3]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for px in rgba.as_chunks::<4>().0 {
        let l = night_lift(
            (u32::from(px[0]) * 299 + u32::from(px[1]) * 587 + u32::from(px[2]) * 114) / 1000,
        );
        for a in amber {
            out.push((l * u32::from(a) / 255) as u8);
        }
        out.push(px[3]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row of `n` bins at `db` dB (power), with `bump` dB more on bin `at`.
    fn row(db: f32, at: Option<(usize, f32)>) -> Vec<f32> {
        let mut p = vec![10f32.powf(db / 10.0); 513];
        if let Some((bin, extra)) = at {
            p[bin] = 10f32.powf((db + extra) / 10.0);
        }
        p
    }

    fn pixel(img: &(usize, usize, Vec<u8>), row_from_top: usize, col: usize) -> [u8; 3] {
        let i = (row_from_top * img.0 + col) * 4;
        [img.2[i], img.2[i + 1], img.2[i + 2]]
    }

    #[test]
    fn amber_keeps_black_and_scales_white_to_the_colour() {
        let out = amber_rgba(&[0, 0, 0, 255, 255, 255, 255, 255], [200, 120, 64]);
        assert_eq!(&out[..4], &[0, 0, 0, 255]);
        assert_eq!(&out[4..], &[200, 120, 64, 255]);
        // a mid grey gives its lifted share of it, and the colour map's blue is gone
        let out = amber_rgba(&[0, 0, 255, 255], [200, 120, 64]);
        assert!(out[2] < out[0], "no blue cast: {out:?}");
        // T39.17: a weak signal is lifted above the noise, black stays black, the top stays the colour
        assert!(
            night_lift(80) > 80
                && night_lift(20) < 60
                && night_lift(0) == 0
                && night_lift(255) == 255
        );
        let c = color_image(1, 1, &[255, 255, 255, 255], None);
        assert_eq!(c.pixels[0], egui::Color32::WHITE);
    }

    #[test]
    fn the_horizontal_picture_is_the_vertical_one_turned_with_the_newest_at_the_right() {
        let mut h = WfHistory::default();
        for k in 0..5 {
            h.push_row(
                &row(
                    -60.0 + k as f32,
                    if k == 4 { Some((128, 30.0)) } else { None },
                ),
                0.0,
            );
        }
        let v = h.rgba(45.0, true, &Style::default());
        let t = h.rgba_horizontal(45.0, true, &Style::default());
        assert_eq!((t.0, t.1), (ROWS, COLS));
        for c in [0usize, 50, 128 - FIRST_BIN, COLS - 1] {
            // newest row of the vertical picture (top) is the rightmost column of the horizontal one
            let vi = c * 4;
            let ti = (c * ROWS + (ROWS - 1)) * 4;
            assert_eq!(&v.2[vi..vi + 4], &t.2[ti..ti + 4], "column {c}");
            // the oldest row written (4 rows back) is 4 columns to the left
            let vj = (4 * COLS + c) * 4;
            let tj = (c * ROWS + (ROWS - 5)) * 4;
            assert_eq!(&v.2[vj..vj + 4], &t.2[tj..tj + 4], "older column {c}");
        }
    }

    #[test]
    fn the_time_scale_ticks_every_two_seconds_back_from_the_newest_column() {
        // the history is ROWS columns of one row each: about 8.2 s
        let ticks = time_ticks(ROWS, COLUMN_S, 2);
        assert_eq!(
            ticks.iter().map(|t| t.0).collect::<Vec<_>>(),
            vec![2, 4, 6, 8]
        );
        let total = ROWS as f32 * COLUMN_S as f32;
        for (s, frac) in &ticks {
            assert!((frac - *s as f32 / total).abs() < 1e-6, "{s} s");
        }
        assert!(
            time_ticks(ROWS, COLUMN_S, 10).is_empty(),
            "a step past the history gives no tick"
        );
        assert!(
            time_ticks(ROWS, COLUMN_S, 0).is_empty(),
            "a zero step gives none"
        );
        assert_eq!(time_ticks(0, COLUMN_S, 2), Vec::new());
    }

    #[test]
    fn labels_stay_beside_their_own_tones_and_apart_from_each_other() {
        // a lone label stays at its tone; a label may move down by half a row, no further
        assert_eq!(
            place_labels(&[10.0, 60.0], 13.0),
            vec![Some(10.0), Some(60.0)]
        );
        // 12 is one row below 10: its label would move 11 points, so it is left out; the label of 14 is then at 23 (9 points
        // from 14, beyond half a row) and is left out too; the 60 keeps its place
        assert_eq!(
            place_labels(&[10.0, 12.0, 14.0, 60.0], 13.0),
            vec![Some(10.0), None, None, Some(60.0)],
            "the tones that are too close to the one above them have no label of their own"
        );
        // 0 and 12 with a row of 13: the second label moves to 13, one point from its tone
        assert_eq!(
            place_labels(&[12.0, 0.0], 13.0),
            vec![Some(13.0), Some(0.0)],
            "the result is in the order of the input, the order of the heights decides the placing"
        );
        // no two labels are closer than the gap, and no label is more than half a row from its tone
        let tones: Vec<f32> = (0..40).map(|i| (i * 37 % 211) as f32 * 0.9).collect();
        let placed = place_labels(&tones, 17.0);
        let mut shown: Vec<f32> = placed.iter().flatten().copied().collect();
        shown.sort_by(f32::total_cmp);
        assert!(
            shown.windows(2).all(|w| w[1] - w[0] >= 17.0 - 1e-3),
            "{shown:?}"
        );
        for (t, p) in tones.iter().zip(&placed) {
            if let Some(y) = p {
                assert!(
                    *y >= *t - 1e-3 && *y - *t <= 8.5 + 1e-3,
                    "tone {t} label {y}"
                );
            }
        }
    }

    /// The colour of a level on the scale of the default look (the picture's own colour, opaque).
    fn palette_rgba(v: f32) -> [u8; 4] {
        let c = crate::waterfall_look::default_lut()[level_index(v)];
        [c[0], c[1], c[2], 255]
    }

    #[test]
    fn the_palette_runs_from_the_dark_end_to_a_colour_that_is_not_white() {
        // the scale of the default look (classic, T39.27): its first and last stops
        let stops = crate::waterfall_look::look_of("classic").stops;
        let (dark, top) = (stops[0], stops[stops.len() - 1]);
        assert_eq!(palette_rgba(0.0), [dark[0], dark[1], dark[2], 255]);
        assert_eq!(palette_rgba(1.0), [top[0], top[1], top[2], 255]);
        assert_ne!(top, [255, 255, 255]);
        assert_eq!(palette_rgba(7.0), palette_rgba(1.0), "clamped");
        assert_eq!(palette_rgba(f32::NAN), palette_rgba(0.0));
        // a step of the scale changes the colour a little (smooth)
        let (a, b) = (palette_rgba(0.5), palette_rgba(0.505));
        let d: i32 = (0..3)
            .map(|i| (i32::from(a[i]) - i32::from(b[i])).abs())
            .sum();
        assert!(d < 12, "{a:?} {b:?}");
    }

    #[test]
    fn the_levels_of_a_flat_row_are_its_level_and_a_bump_is_the_peak_only_if_wide() {
        let db: Vec<f32> = row(-60.0, None)[FIRST_BIN..=LAST_BIN]
            .iter()
            .map(|&p| 10.0 * p.log10())
            .collect();
        let (floor, peak) = row_levels(&db);
        assert!((floor + 60.0).abs() < 1e-3 && (peak + 60.0).abs() < 1e-3);
        // one loud bin is not the peak of the row: the peak is the loudest 1 % of the bins
        let mut bumped = db.clone();
        bumped[100] += 30.0;
        let (_, peak) = row_levels(&bumped);
        assert!(
            (peak + 60.0).abs() < 1e-3,
            "one bin is not the peak: {peak}"
        );
    }

    /// T44.41: a receiver that was away leaves silence; the noise after it is as dark as the noise before.
    #[test]
    fn silence_does_not_move_the_scale() {
        let mut h = WfHistory::default();
        let noise = vec![1e-6f32; COLS];
        for _ in 0..40 {
            h.write_column(&noise, (0, 4), 0.0);
        }
        let before = h.column(0).unwrap().levels;
        for _ in 0..30 {
            h.write_column(&[0.0; COLS], (0, 4), 0.0);
        }
        h.write_column(&noise, (0, 4), 0.0);
        let after = h.column(0).unwrap().levels;
        assert!(
            (before.0 - after.0).abs() < 0.01 && (before.1 - after.1).abs() < 0.01,
            "{before:?} {after:?}"
        );
        assert!((before.2 - after.2).abs() < 0.01, "{before:?} {after:?}");
    }

    #[test]
    fn manual_scale_is_the_engine_picture_and_auto_scale_follows_floor_and_peak() {
        assert_eq!(scale_of(-60.0, -20.0, 45.0, false), (-65.0, 45.0));
        // auto: floor -60 dB, peak -20 dB: from -63 dB, the natural span is -17 + 3 + 63 = 46 dB
        let (lo, span) = scale_of(-60.0, -20.0, DEFAULT_RANGE_DB, true);
        assert!(
            (lo + 63.0).abs() < 1e-4 && (span - 46.0).abs() < 1e-4,
            "{lo} {span}"
        );
        // a quiet band: the span is not stretched below 24 dB
        let (_, span) = scale_of(-60.0, -59.0, DEFAULT_RANGE_DB, true);
        assert!((span - AUTO_MIN_SPAN_DB).abs() < 1e-4, "{span}");
        // the contrast setting is an offset in auto: 20 dB less range is 20 dB less span (not below 12 dB)
        let (_, narrow) = scale_of(-60.0, -20.0, 25.0, true);
        assert!((narrow - 26.0).abs() < 1e-4, "{narrow}");
        let (_, tiny) = scale_of(-60.0, -59.0, 25.0, true);
        assert!((tiny - 12.0).abs() < 1e-4, "{tiny}");
    }

    #[test]
    fn a_quiet_band_stays_dark_and_a_loud_flat_band_does_not_turn_white() {
        for level in [-90.0_f32, -60.0, -30.0] {
            let mut h = WfHistory::default();
            for _ in 0..40 {
                h.push_row(&row(level, None), 0.0);
            }
            let img = h.rgba(DEFAULT_RANGE_DB, true, &Style::default());
            for col in [0, 200, 400] {
                let p = pixel(&img, 0, col);
                assert!(
                    p.iter().all(|&c| c < 80),
                    "flat band at {level} dB is dark in auto: {p:?}"
                );
            }
        }
    }

    #[test]
    fn a_signal_stands_out_and_is_coloured_not_white() {
        let mut h = WfHistory::default();
        for _ in 0..40 {
            h.push_row(&row(-60.0, None), 0.0);
        }
        h.push_row(&row(-60.0, Some((128, 35.0))), 0.0);
        let img = h.rgba(DEFAULT_RANGE_DB, true, &Style::default());
        let col = 128 - FIRST_BIN;
        let hot = pixel(&img, 0, col);
        assert!(
            hot[0] > 200 && hot[2] < 100,
            "the signal is orange: {hot:?}"
        );
        assert_ne!(hot, [255, 255, 255]);
        let noise = pixel(&img, 0, 10);
        assert!(
            noise.iter().all(|&c| c < 80),
            "the noise next to it is dark: {noise:?}"
        );
    }

    #[test]
    fn manual_mode_keeps_the_old_darkness_of_the_noise() {
        let mut h = WfHistory::default();
        for _ in 0..40 {
            h.push_row(&row(-60.0, None), 0.0);
        }
        let img = h.rgba(45.0, false, &Style::default());
        // 5 dB over the floor of 45 dB: 0.111 of the scale, the same darkness as the engine's picture
        let p = pixel(&img, 0, 3);
        assert_eq!(
            p,
            [
                palette_rgba(5.0 / 45.0)[0],
                palette_rgba(5.0 / 45.0)[1],
                palette_rgba(5.0 / 45.0)[2]
            ]
        );
    }

    #[test]
    fn rows_not_yet_written_are_the_ground_of_the_look_and_the_history_is_redrawn() {
        let mut h = WfHistory::default();
        let (w, hgt, px) = h.rgba(45.0, true, &Style::default());
        assert_eq!((w, hgt), (COLS, ROWS));
        // the ground is the dark end of the look (T39.27: classic), not black
        let g = Style::default().bg;
        assert!(px.chunks(4).all(|p| p == [g[0], g[1], g[2], 255]));
        assert_eq!(h.version(), 0);
        h.push_row(&row(-60.0, None), 0.0);
        assert_eq!(h.version(), 1);
        h.push_row(&[1.0; 10], 0.0);
        assert_eq!(h.version(), 1, "a short row is ignored");
        let auto = h.rgba(45.0, true, &Style::default());
        let manual = h.rgba(45.0, false, &Style::default());
        assert_ne!(
            auto.2, manual.2,
            "the same rows, drawn with the other scale"
        );
    }

    /// T39.22: the look draws its own scale (its endpoints, not the default's); the default look is classic (T39.27).
    #[test]
    fn a_look_draws_its_own_scale_and_the_default_is_classic() {
        let mut h = WfHistory::default();
        for _ in 0..40 {
            h.push_row(&row(-60.0, None), 0.0);
        }
        h.push_row(&row(-60.0, Some((128, 35.0))), 0.0);
        let def = h.rgba(DEFAULT_RANGE_DB, true, &Style::default());
        let old = h.rgba(DEFAULT_RANGE_DB, true, &Style::of("classic", 0));
        assert_eq!(def.2, old.2);
        let neon = h.rgba(DEFAULT_RANGE_DB, true, &Style::of("neon", 0));
        assert_ne!(neon.2, def.2, "another look is another picture");
        // the top of the scale of Neon is its last stop (a cyan), not white
        let style = Style::of("neon", 0);
        assert_eq!(style.lut[255], [0x3d, 0xf2, 0xff]);
        assert_eq!(cell_rgba(&style, 1.0, 0.0), [0x3d, 0xf2, 0xff, 255]);
    }

    /// T39.26: the rows not yet written are the ground colour of the look in both views, not black.
    #[test]
    fn the_empty_history_is_the_ground_of_the_look() {
        let h = WfHistory::default();
        let style = Style::of("paper", 0);
        let ground = [style.bg[0], style.bg[1], style.bg[2], 255];
        let (w, hh, img) = h.rgba(DEFAULT_RANGE_DB, true, &style);
        assert!(
            img.chunks(4).all(|p| p == ground),
            "the vertical picture is the ground"
        );
        assert_eq!((w, hh), (COLS, ROWS));
        let (_, _, him) = h.rgba_horizontal(DEFAULT_RANGE_DB, true, &style);
        assert!(
            him.chunks(4).all(|p| p == ground),
            "the horizontal picture is the ground"
        );
    }

    /// T39.22: the fade mixes the old rows towards the ground: the newest row is the scale's own colour, the oldest is
    /// between that colour and the ground.
    #[test]
    fn the_fade_takes_the_old_rows_to_the_ground() {
        let mut h = WfHistory::default();
        for _ in 0..ROWS {
            h.push_row(&row(-30.0, None), 0.0);
        }
        let plain = h.rgba(DEFAULT_RANGE_DB, true, &Style::of("classic", 0));
        let style = Style::of("classic", 100);
        let faded = h.rgba(DEFAULT_RANGE_DB, true, &style);
        assert_eq!(
            pixel(&faded, 0, 3),
            pixel(&plain, 0, 3),
            "the newest row is untouched"
        );
        let (old_f, old_p) = (pixel(&faded, ROWS - 1, 3), pixel(&plain, ROWS - 1, 3));
        assert_ne!(old_f, old_p, "the fade changes the old rows");
        for i in 0..3 {
            let (lo, hi) = (old_p[i].min(style.bg[i]), old_p[i].max(style.bg[i]));
            assert!(
                (lo..=hi).contains(&old_f[i]),
                "channel {i}: {old_f:?} between {old_p:?} and the ground"
            );
        }
    }

    /// T39.22: the glow spreads a bright cell to its neighbours and not far away; black stays black.
    #[test]
    fn the_glow_spreads_a_bright_cell_and_keeps_black_black() {
        let (w, h) = (16usize, 16usize);
        let mut rgba = vec![0u8; w * h * 4];
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        let c = (8 * w + 8) * 4;
        rgba[c..c + 3].copy_from_slice(&[255, 255, 255]);
        let glow = bloom_rgba(w, h, &rgba);
        assert_eq!(glow.len(), w * h * 4);
        let near = (8 * w + 9) * 4;
        assert!(glow[near] > 0, "a neighbour of the bright cell glows");
        let far = 0;
        assert_eq!(&glow[far..far + 3], &[0, 0, 0], "far away it stays black");
        assert!(glow.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        assert!(bloom_rgba(0, 0, &[]).is_empty());
    }

    /// T39.22: the ridge look reads the levels of a row across a part of the picture; a row not yet written gives zeros.
    #[test]
    fn the_ridge_look_reads_a_row_across_a_part_of_the_picture() {
        let mut h = WfHistory::default();
        assert_eq!(h.units_row(0, 45.0, true, 5, 0.0, 1.0), vec![0.0; 5]);
        h.push_row(&row(-60.0, Some((128, 35.0))), 0.0);
        // one sample per column: the bump (column 128 - FIRST_BIN) is the top, the rest is the dark end
        let whole = h.units_row(0, 45.0, true, COLS, 0.0, 1.0);
        assert_eq!(whole.len(), COLS);
        assert!(
            whole[128 - FIRST_BIN] > 0.9,
            "the bump is the top of the row"
        );
        assert!(whole[10] < 0.2, "the noise is dark");
        let part = h.units_row(0, 45.0, true, 9, 0.0, 0.1);
        assert!(part.iter().all(|&v| v < 0.2), "the left tenth has no bump");
        assert!(h.level_now(128 - FIRST_BIN, 45.0, true) > 0.9);
        assert_eq!(h.level_now(COLS + 1, 45.0, true), 0.0);
    }

    /// UX38-2, D-1: the edge flash reads the newest decoder row, so it follows the keying at any speed: a loud row
    /// lights the flash at once, and a quiet row after it puts the flash out, although the column is still being made.
    #[test]
    fn the_edge_flash_follows_the_newest_decoder_row_at_any_speed() {
        let mut h = WfHistory::with_speed(1);
        assert_eq!(h.level_now(128 - FIRST_BIN, 45.0, true), 0.0, "no row yet");
        h.push_row(&row(-60.0, Some((128, 35.0))), 0.0);
        assert!(h.level_now(128 - FIRST_BIN, 45.0, true) > 0.9);
        h.push_row(&row(-60.0, None), 0.0);
        assert!(
            h.level_now(128 - FIRST_BIN, 45.0, true) < 0.3,
            "the quiet row puts the flash out"
        );
    }

    /// CR38-6: a clear forgets the newest row, so no flash stays lit; the next row is read again.
    #[test]
    fn a_clear_takes_the_edge_flash_away() {
        let mut h = WfHistory::with_speed(1);
        h.push_row(&row(-60.0, Some((128, 35.0))), 0.0);
        assert!(h.level_now(128 - FIRST_BIN, 45.0, true) > 0.9);
        h.clear_now();
        assert_eq!(
            h.level_now(128 - FIRST_BIN, 45.0, true),
            0.0,
            "the clear puts the flash out"
        );
        h.push_row(&row(-60.0, None), 0.0);
        assert!(h.level_now(128 - FIRST_BIN, 45.0, true) < 0.3);
    }

    /// UX38-3: the step of the time scale is the finest that keeps the labels apart (16 px more than the longest label).
    #[test]
    fn the_time_scale_step_keeps_its_labels_apart_at_any_speed() {
        // a monospace label of 7 px a character
        let label = |secs: u32| format!("-{secs} s").len() as f32 * 7.0;
        for (speed, width) in [(1u32, 1000.0f32), (4, 1000.0), (8, 1000.0), (4, 300.0)] {
            let column_s = 1.0 / f64::from(speed);
            let step = time_step_s(ROWS, column_s, width, label);
            assert!(TIME_STEPS_S.contains(&step), "{speed}/s: step {step}");
            let total = ROWS as f64 * column_s;
            let spacing = (f64::from(step) / total) as f32 * width;
            let ticks = time_ticks(ROWS, column_s, step);
            let longest = ticks.last().map_or(0.0, |t| label(t.0));
            assert!(
                step == 60 || spacing >= longest + TIME_LABEL_GAP,
                "{speed}/s at {width} px: the labels overlap ({spacing} < {longest} + 16)"
            );
            // the next finer step does not fit, so the step is the finest
            if let Some(i) = TIME_STEPS_S.iter().position(|&s| s == step) {
                if i > 0 {
                    let finer = TIME_STEPS_S[i - 1];
                    let t = time_ticks(ROWS, column_s, finer);
                    let w = t.last().map_or(0.0, |t| label(t.0));
                    let sp = (f64::from(finer) / total) as f32 * width;
                    assert!(sp < w + TIME_LABEL_GAP, "{speed}/s: {finer} s would fit");
                }
            }
        }
        // the page's figures: 4 rows a second on a 1000 px picture gives the step of 5 s (the labels of 2 s would overlap)
        assert_eq!(time_step_s(ROWS, 0.25, 1000.0, label), 5);
    }
}

#[cfg(test)]
mod top_label_tests {
    use super::*;

    #[test]
    fn a_label_takes_its_full_text_where_it_is_clear_else_its_short_form_else_nothing() {
        // gap 4: A is clear; B's full text touches A, its short form (62..92) is clear; C is clear of B's short form and of A;
        // D's full text touches C and its short form touches C too
        let items = [
            ((0.0, 60.0), Some((0.0, 40.0))),
            ((50.0, 110.0), Some((64.0, 94.0))),
            ((100.0, 160.0), Some((100.0, 130.0))),
            ((90.0, 150.0), Some((90.0, 120.0))),
        ];
        let got = place_top_labels(&items, 4.0);
        assert_eq!(
            got,
            [
                TopLabel::Full,
                TopLabel::Short,
                TopLabel::Full,
                TopLabel::Hidden
            ],
            "{got:?}"
        );
        // labels far apart are all in full; a label without a short form is hidden where it touches
        let far = [((0.0, 60.0), None), ((200.0, 260.0), None)];
        assert_eq!(place_top_labels(&far, 4.0), [TopLabel::Full; 2]);
        let touching = [((0.0, 60.0), None), ((30.0, 90.0), None)];
        assert_eq!(
            place_top_labels(&touching, 4.0),
            [TopLabel::Full, TopLabel::Hidden]
        );
    }
}

#[cfg(test)]
mod speed_tests {
    use super::*;

    /// A spectrum row of `db` in every bin, bin `bin` raised by `extra` dB (linear power, as the decoder gives it).
    fn row(db: f32, bin: usize, extra: f32) -> Vec<f32> {
        let mut p = vec![10f32.powf(db / 10.0); 513];
        p[bin] = 10f32.powf((db + extra) / 10.0);
        p
    }

    #[test]
    fn a_column_holds_the_decoder_rows_of_its_share_of_a_second() {
        // at 4 columns a second a column is about 8 decoder rows (31.25 / 4 = 7.8), at 8 about 4 (3.9)
        let at4: Vec<u64> = (0..32).map(|n| speed_group(n, 4)).collect();
        assert_eq!(at4[0], 0);
        assert_eq!(at4[7], 0);
        assert_eq!(at4[8], 1);
        assert_eq!(at4[23], 2);
        assert_eq!(at4[24], 3);
        // 1000 decoder rows are 32 s: 128 columns at 4 a second, 256 at 8
        assert_eq!(speed_group(1000, 4) - speed_group(0, 4), 128);
        assert_eq!(speed_group(1000, 8) - speed_group(0, 8), 256);
    }

    /// T39.64: at a speed of M columns a second the history makes M columns a second (the decoder makes 31.25 rows a second), for
    /// every speed of the range, up to the largest (31, nearly every decoder row).
    #[test]
    fn every_speed_of_the_range_makes_that_many_columns_a_second() {
        // 3125 decoder rows are 100 s
        for m in [1u32, 4, 8, 12, 16, 24, SPEED_MAX] {
            let columns = speed_group(3125, m) - speed_group(0, m);
            let want = 100 * u64::from(m);
            assert!(
                columns.abs_diff(want) <= 1,
                "speed {m}: {columns} columns in 100 s, wanted {want}"
            );
        }
        assert_eq!(SPEED_MAX, 31, "the range of the setting (T39.64)");
    }

    #[test]
    fn the_setting_is_clamped_and_the_time_scale_follows_it() {
        let mut h = WfHistory::default();
        assert_eq!(
            h.column_s(),
            COLUMN_S,
            "every decoder row is a column by default"
        );
        h.set_rows_per_s(4);
        assert!((h.column_s() - 0.25).abs() < 1e-12);
        h.set_rows_per_s(100);
        assert!(
            (h.column_s() - 1.0 / f64::from(SPEED_MAX)).abs() < 1e-12,
            "clamped to the largest speed (T39.64)"
        );
        h.set_rows_per_s(0);
        assert_eq!(h.column_s(), COLUMN_S);
    }

    #[test]
    fn a_slow_picture_writes_one_column_per_group_and_keeps_the_loudest_bin() {
        let mut h = WfHistory::default();
        h.set_rows_per_s(4);
        // 32 decoder rows make four groups; the loud bin is in decoder row 10 (the second group, rows 8..15), so the
        // quiet rows around it do not hide it. The fourth group waits for its next row.
        for n in 0..32 {
            let extra = if n == 10 { 30.0 } else { 0.0 };
            h.push_row(&row(-60.0, 100 + FIRST_BIN, extra), 0.0);
        }
        assert_eq!(h.version(), 3, "three columns written");
        let loud = 10.0 * (10f32.powf(-30.0 / 10.0) + 1e-12).log10();
        let quiet = 10.0 * (10f32.powf(-60.0 / 10.0) + 1e-12).log10();
        assert!(
            (h.db[COLS + 100] - loud).abs() < 1e-3,
            "the second column has the tone"
        );
        assert!(
            (h.db[100] - quiet).abs() < 1e-3,
            "the first column does not"
        );
        assert!((h.db[2 * COLS + 100] - quiet).abs() < 1e-3);
        // a change of speed writes the column being made
        h.set_rows_per_s(8);
        assert_eq!(h.version(), 4);
    }

    /// FUNC6.2: the picture knows when each of its columns began, also after a change of the speed.
    #[test]
    fn a_moment_has_its_place_on_the_picture_at_any_speed() {
        let mut h = WfHistory::with_speed(4);
        assert_eq!((h.place_of(1.0), h.begins_s()), (None, None));
        // the decoder row `n` is 256 samples long and comes with the time of its middle
        let mut n = 0u32;
        let mut feed = |h: &mut WfHistory, rows: u32| {
            for _ in 0..rows {
                h.push_row(&row(-60.0, 100, 0.0), (f64::from(n) + 0.5) * 0.032);
                n += 1;
            }
        };
        feed(&mut h, 250); // 8 s
        let begins = h.begins_s().unwrap();
        assert!(
            begins.abs() < 1e-9,
            "the first column begins with the stream: {begins}"
        );
        let at = |h: &WfHistory, t: f64| h.place_of(t).unwrap();
        // the newest column written ends about where the one being made begins (at 7.75 s)
        assert!((at(&h, 7.75) - ROWS as f64).abs() < 0.2, "{}", at(&h, 7.75));
        // a second is four columns
        assert!((at(&h, 6.0) - at(&h, 5.0) - 4.0).abs() < 0.2);
        h.set_rows_per_s(8);
        feed(&mut h, 250);
        assert!(
            (at(&h, 15.0) - at(&h, 14.0) - 8.0).abs() < 0.3,
            "eight at the new speed"
        );
        assert!(
            (at(&h, 6.0) - at(&h, 5.0) - 4.0).abs() < 0.2,
            "four in the part drawn before"
        );
        assert!(
            (at(&h, 15.87) - ROWS as f64).abs() < 0.4,
            "{}",
            at(&h, 15.87)
        );
        // a playback that starts again: the columns stay, their times do not
        h.forget_times();
        assert_eq!((h.place_of(14.0), h.begins_s()), (None, None));
    }

    /// FUNC6.2: the same moment has the same place on the picture of the page: both read `testdata/ui/wf-letter-places.json` (described in
    /// `tools/web/test-wf-letter-places.mjs`).
    #[test]
    fn a_moment_has_the_same_place_as_on_the_page() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../../../testdata/ui/wf-letter-places.json"))
                .unwrap();
        let quiet = row(-60.0, 100, 0.0);
        for scene in v["scenes"].as_array().unwrap() {
            let mut h = WfHistory::with_speed(scene["speed"].as_u64().unwrap() as u32);
            let mut t = 0.0;
            for step in scene["steps"].as_array().unwrap() {
                if let Some(speed) = step["speed"].as_u64() {
                    h.set_rows_per_s(speed as u32);
                }
                t += step["gap_s"].as_f64().unwrap_or(0.0);
                for _ in 0..step["rows"].as_u64().unwrap_or(0) {
                    h.push_row(&quiet, t + HALF_ROW_S);
                    t += COLUMN_S;
                }
            }
            for place in scene["places"].as_array().unwrap() {
                let at = place[0].as_f64().unwrap();
                match (h.place_of(at), place[1].as_f64()) {
                    (Some(got), Some(want)) if (got - want).abs() < 1e-5 => {}
                    (None, None) => {}
                    (got, want) => panic!("{}: {at} s: {got:?}, {want:?}", scene["name"]),
                }
            }
        }
    }

    #[test]
    fn the_decoder_rate_writes_every_row_as_before() {
        let mut h = WfHistory::default();
        for _ in 0..5 {
            h.push_row(&row(-60.0, 100 + FIRST_BIN, 0.0), 0.0);
        }
        assert_eq!(h.version(), 5);
    }

    #[test]
    fn the_level_smoothing_of_a_merged_column_keeps_its_time_constant() {
        assert_eq!(level_alpha(1), LEVEL_ALPHA);
        // four rows of the decoder at once move the level as four rows do one after another
        let four_rows = 1.0 - (1.0 - LEVEL_ALPHA).powi(4);
        assert!((level_alpha(4) - four_rows).abs() < 1e-6);
    }

    /// The generator of `testdata/ui/waterfall-auto-vectors.json` (the same as `makeRow` of `tools/web/test-waterfall-auto.mjs`):
    /// one row of 513 linear power bins.
    fn auto_vector_row(row: u32, sc: &serde_json::Value) -> Vec<f32> {
        fn mix32(mut x: u32) -> u32 {
            x ^= x >> 16;
            x = x.wrapping_mul(0x7feb_352d);
            x ^= x >> 15;
            x = x.wrapping_mul(0x846c_a68b);
            x ^ (x >> 16)
        }
        let f = |k: &str| sc[k].as_f64().unwrap();
        let filter = sc["filter"].as_array().map(|a| {
            (
                a[0].as_u64().unwrap() as usize,
                a[1].as_u64().unwrap() as usize,
            )
        });
        let mut db = vec![0.0f64; COLS];
        for (c, d) in db.iter_mut().enumerate() {
            let u = (f64::from(mix32(row * COLS as u32 + c as u32 + 1) >> 8) + 0.5) / 16_777_216.0;
            let inside = filter.is_none_or(|(lo, hi)| c >= lo && c <= hi);
            *d = if inside { f("noiseDb") } else { f("deadDb") } + 10.0 * (-u.ln()).log10();
        }
        if (row / 8).is_multiple_of(2) {
            db[35] = f("toneDb");
            db[34] = f("toneDb") - 12.0;
            db[36] = f("toneDb") - 12.0;
        }
        let mut p = vec![1e-12f32; 513];
        for (c, d) in db.iter().enumerate() {
            p[FIRST_BIN + c] = 10f64.powf(d / 10.0) as f32;
        }
        p
    }

    /// T39.65: the Auto scale on audio from a narrow filter. The program reads the vectors the page's test reads
    /// (`tools/web/test-waterfall-auto.mjs`): the smoothed levels and the units of the tone, of the noise in the filter and of the empty
    /// part agree within the tolerances of the file; and the numbers that matter hold (the noise is dark, the tone bright).
    #[test]
    fn the_auto_scale_keeps_the_noise_of_a_narrow_filter_dark() {
        let vec: serde_json::Value = serde_json::from_str(include_str!(
            "../../../testdata/ui/waterfall-auto-vectors.json"
        ))
        .unwrap();
        let tol_db = vec["tolerance_db"].as_f64().unwrap() as f32;
        let tol_unit = vec["tolerance_unit"].as_f64().unwrap() as f32;
        for sc in vec["scenarios"].as_array().unwrap() {
            let name = sc["name"].as_str().unwrap();
            let mut h = WfHistory::default();
            for r in 0..sc["rows"].as_u64().unwrap() as u32 {
                h.push_row(&auto_vector_row(r, sc), 0.0);
            }
            let u = h.units_row(0, DEFAULT_RANGE_DB, true, COLS, 0.0, 1.0);
            let mean = |a: usize, b: usize| u[a..=b].iter().sum::<f32>() / (b - a + 1) as f32;
            let got = [
                ("floor", h.floor_db, tol_db),
                ("peak", h.peak_db, tol_db),
                ("active", h.active_db, tol_db),
                ("toneUnit", u[35], tol_unit),
                ("noiseUnit", (mean(12, 30) + mean(41, 55)) / 2.0, tol_unit),
                ("deadUnit", mean(70, 200), tol_unit),
            ];
            for (k, v, tol) in got {
                let want = sc["expected"][k].as_f64().unwrap() as f32;
                assert!((v - want).abs() <= tol, "{name} {k}: {v} vs {want}");
            }
            if name == "narrow" {
                // the whole band's median is the empty part: the old scale would put the noise of the filter high
                let (lo, span) = scale_of(h.floor_db, h.peak_db, DEFAULT_RANGE_DB, true);
                assert!(unit_of(-40.0, lo, span) > 0.4, "the old scale");
                assert!(got[4].1 < 0.2 && got[3].1 > 0.8, "the new scale");
            }
            if name == "wide" {
                assert!(
                    (h.active_db - h.floor_db).abs() < 0.5,
                    "wideband audio keeps its floor"
                );
            }
        }
    }

    #[test]
    fn the_noise_tracker_follows_a_fall_fast_and_a_rise_slowly() {
        let mut n = vec![-50.0f32; 4];
        track_noise(&mut n, &[-70.0; 4], 1, false);
        assert!((n[0] + 51.0).abs() < 1e-4, "a fall moves 5 %: {}", n[0]);
        let mut n = vec![-50.0f32; 4];
        track_noise(&mut n, &[-30.0; 4], 1, false);
        assert!((n[0] + 49.8).abs() < 1e-4, "a rise moves 1 %: {}", n[0]);
        track_noise(&mut n, &[-10.0; 4], 1, true);
        assert_eq!(n[0], -10.0, "a fresh tracker is the row");
        // a column of two rows is two steps
        let mut two = vec![-50.0f32; 1];
        track_noise(&mut two, &[-30.0], 2, false);
        let mut one_by_one = vec![-50.0f32; 1];
        track_noise(&mut one_by_one, &[-30.0], 1, false);
        track_noise(&mut one_by_one, &[-30.0], 1, false);
        assert!((two[0] - one_by_one[0]).abs() < 1e-4);
    }

    #[test]
    fn the_active_floor_is_the_plain_median_when_the_band_has_no_empty_part() {
        let db: Vec<f32> = (0..COLS).map(|c| -60.0 + (c % 7) as f32).collect();
        let noise = db.clone();
        let (plain, _) = row_levels(&db);
        assert!((active_floor(&db, &noise) - plain).abs() < 1e-6);
        // too few active bins: the plain median
        let mut few = vec![-120.0f32; COLS];
        for v in few.iter_mut().take(4) {
            *v = -40.0;
        }
        assert!((active_floor(&few, &few) - row_levels(&few).0).abs() < 1e-6);
        assert_eq!(active_floor(&[], &[]), 0.0);
    }
}
