//! Waterfall image of the audio band: the colour map, the scrolling history and the mapping
//! between frequency and column. Pure logic: no window needed (moved from `cw-app` in T18.1 so
//! the web page uses the same code).

use cw_lang::turns::{FastTurns, FAST_BEFORE_S};

/// First spectrum bin shown (about 203 Hz).
pub(crate) const FIRST_BIN: usize = 26;
/// Last spectrum bin shown (about 3992 Hz: the whole band the spectrum row has, so that the RTTY
/// tones up to 3800 Hz are visible).
pub(crate) const LAST_BIN: usize = 511;
/// Last spectrum bin of the noise floor (about 3500 Hz, where the picture used to end): the floor
/// is the median of the bins up to here, so that the anti-alias roll-off above 3.5 kHz does not
/// lower it and the colours stay what they were when the picture got wider.
const FLOOR_LAST_BIN: usize = 448;
/// Columns (one per bin).
pub const COLS: usize = LAST_BIN - FIRST_BIN + 1;
/// Rows of history (about 8 s at 31.25 rows/s).
pub const ROWS: usize = 256;

/// The lowest tuning frequency of the CW tone field, Hz (T39.61): the lower edge of the detector's range (`cw-dsp`).
pub const TUNE_MIN_HZ: f64 = 200.0;

/// The highest tuning frequency of the CW tone field, Hz (T39.61): the upper edge of the detector's range (`cw-dsp`).
pub const TUNE_MAX_HZ: f64 = 3500.0;

/// The tones that can be listened to: from [`TUNE_MIN_HZ`] to [`TUNE_MAX_HZ`].
pub const TUNE_BAND_HZ: std::ops::RangeInclusive<f64> = TUNE_MIN_HZ..=TUNE_MAX_HZ;
/// Bin spacing in Hz (8000 / 1024).
const BIN_HZ: f64 = 7.8125;
/// Smoothing factor of the noise floor.
const FLOOR_ALPHA: f32 = 0.05;
/// Default dynamic range mapped to the colour scale, in dB (setting `wf_range_db`).
pub const DEFAULT_RANGE_DB: f32 = 45.0;
/// Limits of the range setting, dB.
pub const RANGE_DB_LIMITS: (f32, f32) = (25.0, 70.0);
/// Offset below the floor that is still dark, in dB.
const MARGIN_DB: f32 = 5.0;

/// Colour points of the map: position and RGB.
const STOPS: [(f32, [f32; 3]); 5] = [
    (0.0, [0.0, 0.0, 0.0]),
    (0.25, [0.0, 0.0, 160.0]),
    (0.5, [0.0, 200.0, 200.0]),
    (0.75, [255.0, 255.0, 0.0]),
    (1.0, [255.0, 255.0, 255.0]),
];

/// Maps `v` in `0..=1` to black, blue, cyan, yellow, white (linear in between).
pub fn colormap(v: f32) -> [u8; 4] {
    let v = if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    };
    for w in STOPS.windows(2) {
        let (a, b) = (w[0], w[1]);
        if v <= b.0 {
            let t = (v - a.0) / (b.0 - a.0);
            let mut out = [0u8, 0, 0, 255];
            for (i, o) in out.iter_mut().take(3).enumerate() {
                *o = (a.1[i] + t * (b.1[i] - a.1[i])).round() as u8;
            }
            return out;
        }
    }
    [255, 255, 255, 255]
}

/// Fraction of the image width at which the centre of a frequency's column is drawn.
pub fn hz_to_frac(hz: f64) -> f32 {
    (Waterfall::hz_to_col(hz) + 0.5) / COLS as f32
}

/// The frequency under a position given as a fraction of the image width (not rounded):
/// the inverse of [`hz_to_frac`].
pub fn hover_freq(frac: f32) -> f64 {
    Waterfall::col_to_hz(frac.clamp(0.0, 1.0) * COLS as f32 - 0.5)
}

/// Mouse wheel over the waterfall: one notch (any positive or negative `scroll_y`) moves the tuning
/// by 10 Hz (50 Hz with Shift); up is higher. The result stays in 200-3500 Hz.
pub fn wheel_to_freq(freq_hz: f64, scroll_y: f32, shift: bool) -> f64 {
    wheel_to_freq_by(freq_hz, scroll_y, if shift { 50.0 } else { 10.0 })
}

/// Like [`wheel_to_freq`] with the step chosen by the operator (setting "tuning step"): one notch
/// moves the tuning by `step_hz`; up is higher; the result stays in 200-3500 Hz.
pub fn wheel_to_freq_by(freq_hz: f64, scroll_y: f32, step_hz: f64) -> f64 {
    let step = if step_hz.is_finite() {
        step_hz.abs()
    } else {
        10.0
    };
    let d = if scroll_y > 0.0 {
        step
    } else if scroll_y < 0.0 {
        -step
    } else {
        0.0
    };
    (freq_hz + d).clamp(TUNE_MIN_HZ, TUNE_MAX_HZ)
}

/// How many of the four meter segments are lit for an input peak in dBFS: none for silence
/// (below -100), then one for below -40, two for -40 to -20, three for -20 to -6, four above.
pub fn segments_for(dbfs: f32) -> usize {
    if !dbfs.is_finite() || dbfs < -100.0 {
        0
    } else if dbfs < -40.0 {
        1
    } else if dbfs < -20.0 {
        2
    } else if dbfs < -6.0 {
        3
    } else {
        4
    }
}

/// A peak above this level (dBFS) is an overload.
pub const OVERLOAD_DBFS: f32 = -1.0;
/// The overload warning stays this long (stream seconds).
pub const OVERLOAD_SHOWN_S: f64 = 2.0;

/// True when the input peak is an overload (above -1 dBFS).
pub fn overloaded(dbfs: f32) -> bool {
    dbfs.is_finite() && dbfs > OVERLOAD_DBFS
}

/// Ticks of the frequency axis: the real start of the image (rounded to 10 Hz), then every
/// 500 Hz; the last label carries the unit.
pub fn axis_ticks() -> Vec<(f64, String)> {
    let first = (Waterfall::col_to_hz(0.0) / 10.0).round() * 10.0;
    let mut v = vec![(first, format!("{first:.0}"))];
    let mut hz = 500.0;
    while hz <= Waterfall::col_to_hz(COLS as f32 - 1.0) {
        v.push((hz, format!("{hz:.0}")));
        hz += 500.0;
    }
    if let Some(last) = v.last_mut() {
        last.1.push_str(" Hz");
    }
    v
}

/// The display span presets of the waterfall (setting "waterfall span"): the whole band, a wide
/// CW view and a narrow one. Only the picture is cropped; the spectrum rows and the decoding are
/// not touched.
pub const SPAN_NAMES: [&str; 3] = ["full", "wide", "cw"];

/// Edges of a span preset as fractions of the image width `(left, right)`; unknown names give the
/// whole image.
pub fn span_fracs(name: &str) -> (f32, f32) {
    match name {
        "wide" => (hz_to_frac(200.0), hz_to_frac(2000.0)),
        "cw" => (hz_to_frac(300.0), hz_to_frac(1200.0)),
        _ => (0.0, 1.0),
    }
}

/// The edges of a span preset, Hz ([`span_fracs`]).
pub fn span_hz(name: &str) -> (f64, f64) {
    let (a, b) = span_fracs(name);
    (hover_freq(a), hover_freq(b))
}

/// Margin kept between an RTTY tone and the edge of the span, Hz.
const TONE_MARGIN_HZ: f64 = 30.0;

/// The span that is drawn: the chosen one, or, for RTTY (`tones_hz` = the two tones), the next wider
/// one that holds both tones with a margin, the whole band at the latest. CW (`None`) draws the
/// chosen span. Only the picture changes.
pub fn span_for_tones(name: &'static str, tones_hz: Option<(f64, f64)>) -> &'static str {
    let Some((a, b)) = tones_hz else {
        return name;
    };
    let (lo, hi) = (a.min(b) - TONE_MARGIN_HZ, a.max(b) + TONE_MARGIN_HZ);
    // from the narrowest to the whole band; start at the chosen one
    let start = ["cw", "wide", "full"]
        .iter()
        .position(|n| *n == name)
        .unwrap_or(2);
    for n in &["cw", "wide", "full"][start..] {
        let (fa, fb) = span_fracs(n);
        if hz_to_frac(lo) >= fa && hz_to_frac(hi) <= fb {
            return n;
        }
    }
    "full"
}

/// The position inside a span (0 = left edge, 1 = right edge) as a fraction of the whole image.
pub fn span_to_image_frac(name: &str, view_frac: f32) -> f32 {
    let (a, b) = span_fracs(name);
    a + view_frac.clamp(0.0, 1.0) * (b - a)
}

/// Where a frequency is inside a span, as a fraction of the span's width (outside 0..1 when the
/// frequency is not in the span).
pub fn hz_to_span_frac(name: &str, hz: f64) -> f32 {
    let (a, b) = span_fracs(name);
    (hz_to_frac(hz) - a) / (b - a)
}

/// The ticks of the frequency axis for a span: for the whole band the usual ones
/// ([`axis_ticks`]), else every 200 Hz (wide) or 100 Hz (narrow) inside the span.
pub fn axis_ticks_in(name: &str) -> Vec<(f64, String)> {
    let (lo, hi, step) = match name {
        "wide" => (200.0, 2000.0, 200.0),
        "cw" => (300.0, 1200.0, 100.0),
        _ => return axis_ticks(),
    };
    let mut v = Vec::new();
    let mut hz = lo;
    while hz <= hi + 1e-9 {
        v.push((hz, format!("{hz:.0}")));
        hz += step;
    }
    if let Some(last) = v.last_mut() {
        last.1.push_str(" Hz");
    }
    v
}

/// Rounds a clicked position (fraction of the width, 0..=1) to a tuning frequency:
/// multiple of 5 Hz, limited to the 200–3500 Hz range of the frequency field.
/// Inverse of [`hz_to_frac`] (a column is drawn between `c / COLS` and `(c + 1) / COLS`).
pub fn click_freq(frac: f32) -> f64 {
    let hz = Waterfall::col_to_hz(frac.clamp(0.0, 1.0) * COLS as f32 - 0.5);
    ((hz / 5.0).round() * 5.0).clamp(TUNE_MIN_HZ, TUNE_MAX_HZ)
}

/// Like [`click_freq`] but `None` where the click is outside the tuning range (the dimmed part of the picture, T39.61):
/// the rounded frequency is below [`TUNE_MIN_HZ`] or above [`TUNE_MAX_HZ`]. Such a click tunes nothing.
pub fn click_freq_in_range(frac: f32) -> Option<f64> {
    let hz = Waterfall::col_to_hz(frac.clamp(0.0, 1.0) * COLS as f32 - 0.5);
    let rounded = (hz / 5.0).round() * 5.0;
    (TUNE_MIN_HZ..=TUNE_MAX_HZ)
        .contains(&rounded)
        .then_some(rounded)
}

/// How far (Hz) a click may be from a confirmed track and still tune to the track (T39.67).
pub const SNAP_HZ: f64 = 30.0;

/// A station farther than this many times the capture range from the target is not mentioned (T39.67).
pub const FAR_CAPTURES: f64 = 3.0;

/// What a click or a hover at a frequency means once the confirmed tracks are known (T39.67).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClickTarget {
    /// No track near: the frequency is used as it is.
    Plain(f64),
    /// A confirmed track within [`SNAP_HZ`]: the tuning goes to the track (multiple of 5 Hz).
    Snapped(f64),
    /// Nothing within the capture range of the target, but a station at `station_hz` (a track within
    /// [`FAR_CAPTURES`] times the capture range): the status says so; a click still tunes to the frequency that was clicked.
    Far {
        /// Frequency of the station (multiple of 5 Hz).
        station_hz: f64,
        /// The frequency a click tunes to: the clicked one (multiple of 5 Hz).
        click_hz: f64,
    },
}

impl ClickTarget {
    /// The frequency a click tunes to.
    pub fn tune_hz(self) -> f64 {
        match self {
            ClickTarget::Plain(hz) | ClickTarget::Snapped(hz) => hz,
            ClickTarget::Far { click_hz, .. } => click_hz,
        }
    }
}

/// Decides what a click at `hz` means for the confirmed `tracks_hz` (sorted or not) and the
/// operator's capture range `capture_hz`. Pure arithmetic shared by the program and the page (P3).
pub fn resolve_click(hz: f64, tracks_hz: &[f64], capture_hz: f64) -> ClickTarget {
    let round5 = |x: f64| ((x / 5.0).round() * 5.0).clamp(TUNE_MIN_HZ, TUNE_MAX_HZ);
    let nearest = tracks_hz
        .iter()
        .copied()
        .filter(|t| t.is_finite())
        .min_by(|a, b| (a - hz).abs().total_cmp(&(b - hz).abs()));
    let Some(t) = nearest else {
        return ClickTarget::Plain(round5(hz));
    };
    let d = (t - hz).abs();
    if d <= SNAP_HZ {
        ClickTarget::Snapped(round5(t))
    } else if d > capture_hz && d <= FAR_CAPTURES * capture_hz {
        ClickTarget::Far {
            station_hz: round5(t),
            click_hz: round5(hz),
        }
    } else {
        ClickTarget::Plain(round5(hz))
    }
}

/// The detector of the engine run on the spectrum rows the picture is drawn from, so that the picture
/// knows where the confirmed tracks are (T39.67). The same algorithm and settings as the engine's own
/// detector: it only reads rows and changes no decoding.
#[derive(Clone)]
pub struct TrackFinder {
    detector: cw_dsp::detector::Detector,
    rows: u64,
    /// The rows before this one are not looked at: they hold sound from before the band moved.
    blind_until: u64,
    levels: Vec<Level>,
    keyed: crate::keyed::Keyed,
}

/// How strong a track is kept in the averaged spectrum.
#[derive(Clone, Copy, Debug)]
struct Level {
    id: u32,
    /// The level it was at, falling by [`KEYED_FALL_DB_S`], dB.
    db: f64,
    /// When the track was last looked at and last at that level, s.
    seen_s: f64,
    keyed_s: f64,
}

/// A signal that is gone falls by up to 2 dB a second in the averaged spectrum of the detector, and by less where the floor falls with it; one that is
/// keyed keeps its level, dB/s.
const KEYED_FALL_DB_S: f64 = 0.5;

/// The rows whose window reaches back over one moment.
const WINDOW_ROWS: u64 = 4;
/// A track whose level fell for longer than this is not heard now, s: the averaged spectrum shows a signal that is gone for many seconds, but
/// one that is keyed raises it with every element.
const HEARD_S: f64 = 3.0;

impl Default for TrackFinder {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for TrackFinder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrackFinder")
            .field("rows", &self.rows)
            .finish()
    }
}

impl TrackFinder {
    /// A finder that has seen no rows.
    pub fn new() -> Self {
        TrackFinder {
            detector: cw_dsp::detector::Detector::new(cw_dsp::detector::DetectorConfig {
                // as the engine in `Multi` (T26.1): a busy band does not evict live tracks
                max_tracks: 32,
                ..cw_dsp::detector::DetectorConfig::default()
            }),
            rows: 0,
            blind_until: 0,
            levels: Vec::new(),
            keyed: crate::keyed::Keyed::default(),
        }
    }

    /// Feeds one spectrum row (513 linear power bins; a short row is ignored).
    pub fn push_row(&mut self, power: &[f32]) {
        if power.len() < cw_dsp::spectrum::SPEC_BINS {
            return;
        }
        self.keyed.push_row(power);
        if self.rows >= self.blind_until && self.detector.push_row(self.rows, power) {
            let was = std::mem::take(&mut self.levels);
            self.levels.extend(self.detector.tracks().iter().map(|t| {
                let (db, seen_s) = (f64::from(t.snr_db), t.last_seen_s);
                let new = Level {
                    id: t.id,
                    db,
                    seen_s,
                    keyed_s: seen_s,
                };
                let old = was.iter().find(|w| w.id == t.id);
                old.map_or(new, |w| {
                    let falls_to = w.db - KEYED_FALL_DB_S * (seen_s - w.seen_s);
                    if seen_s <= w.seen_s {
                        *w
                    } else if db >= falls_to {
                        new
                    } else {
                        Level {
                            db: falls_to,
                            seen_s,
                            ..*w
                        }
                    }
                })
            }));
        }
        self.rows += 1;
    }

    /// The stream time of the next row, s.
    fn now_s(&self) -> f64 {
        self.rows as f64 * cw_dsp::spectrum::SPEC_HOP as f64 / 8000.0
    }

    /// The dial of the radio, or a tuning from the program, moved the tones by `delta_hz`: the tracks go with them, as those of the engine do.
    pub fn shift(&mut self, delta_hz: f64) {
        if !delta_hz.is_finite() || delta_hz == 0.0 {
            return;
        }
        self.detector.shift(delta_hz);
        self.keyed.clear();
        let mut rows = WINDOW_ROWS;
        if FastTurns::is_fast(delta_hz) {
            self.detector.restart(self.now_s() - FAST_BEFORE_S);
            rows += crate::engine::blind_rows();
        }
        // the slow end of a fast turn does not open its eyes sooner
        self.blind_until = self.blind_until.max(self.rows + rows);
    }

    /// The radio is somewhere else: nothing that was heard is there.
    pub fn leave(&mut self) {
        self.detector.forget();
        self.keyed.clear();
        self.blind_until = self.rows + WINDOW_ROWS;
    }

    /// Frequencies (Hz) of the tracks that are heard now, in ascending order: those keyed in the last [`HEARD_S`].
    pub fn heard_hz(&self) -> Vec<f64> {
        let since = self.now_s() - HEARD_S;
        let gone = |id: u32| self.levels.iter().any(|l| l.id == id && l.keyed_s < since);
        let heard = self.detector.tracks().iter();
        heard.filter(|t| !gone(t.id)).map(|t| t.freq_hz).collect()
    }

    /// Forgets everything (a new source or a cleared picture).
    pub fn clear(&mut self) {
        *self = Self::new();
    }

    /// Frequencies (Hz) of the confirmed tracks, in ascending order.
    pub fn tracks_hz(&self) -> Vec<f64> {
        self.detector.tracks().iter().map(|t| t.freq_hz).collect()
    }

    /// A clear keyed signal more than `reach_hz` from `tone_hz` and between the edges `shown` of the picture, while none is keyed nearer
    /// ([`crate::keyed::Keyed::elsewhere`]): its tone, Hz.
    pub fn elsewhere(&mut self, tone_hz: f64, reach_hz: f64, shown: (f64, f64)) -> Option<f64> {
        let tracks = self.tracks_hz();
        self.keyed.elsewhere(&tracks, tone_hz, reach_hz, shown)
    }

    /// What a click at `hz` means now (see [`resolve_click`]).
    pub fn resolve(&self, hz: f64, capture_hz: f64) -> ClickTarget {
        resolve_click(hz, &self.tracks_hz(), capture_hz)
    }
}

/// Whether a frequency lies outside the tuning range of the CW tone field (the part of the picture that is dimmed).
pub fn outside_tune_range(hz: f64) -> bool {
    !(TUNE_MIN_HZ..=TUNE_MAX_HZ).contains(&hz)
}

/// Scrolling history of spectrum rows.
#[derive(Clone, Debug)]
pub struct Waterfall {
    /// `ROWS x COLS` pixels, used as a ring buffer of rows.
    pixels: Vec<[u8; 4]>,
    /// Index of the row written next.
    head: usize,
    /// Smoothed noise floor in dB.
    floor_db: f32,
    primed: bool,
    /// Dynamic range of the colour scale, dB.
    range_db: f32,
    /// Counts pushed rows, so the drawing code knows when to refresh the texture.
    version: u64,
}

impl Default for Waterfall {
    fn default() -> Self {
        Self::new()
    }
}

impl Waterfall {
    /// An empty (black) waterfall.
    pub fn new() -> Self {
        Waterfall {
            pixels: vec![[0, 0, 0, 255]; ROWS * COLS],
            head: 0,
            floor_db: 0.0,
            primed: false,
            range_db: DEFAULT_RANGE_DB,
            version: 0,
        }
    }

    /// Sets the dynamic range of the colour scale (limited to [`RANGE_DB_LIMITS`]); it applies to
    /// the rows pushed from now on.
    pub fn set_range_db(&mut self, db: f32) {
        self.range_db = if db.is_finite() {
            db.clamp(RANGE_DB_LIMITS.0, RANGE_DB_LIMITS.1)
        } else {
            DEFAULT_RANGE_DB
        };
    }

    /// Adds one spectrum row (513 linear power bins); shorter input is ignored.
    pub fn push_row(&mut self, power: &[f32]) {
        if power.len() <= LAST_BIN {
            return;
        }
        let db: Vec<f32> = power[FIRST_BIN..=LAST_BIN]
            .iter()
            .map(|&p| 10.0 * (p.max(0.0) + 1e-12).log10())
            .collect();
        let mut sorted = db[..=FLOOR_LAST_BIN - FIRST_BIN].to_vec();
        sorted.sort_by(f32::total_cmp);
        let median = sorted[sorted.len() / 2];
        if self.primed {
            self.floor_db += FLOOR_ALPHA * (median - self.floor_db);
        } else {
            self.floor_db = median;
            self.primed = true;
        }
        let row = &mut self.pixels[self.head * COLS..(self.head + 1) * COLS];
        for (px, d) in row.iter_mut().zip(&db) {
            let v = ((d - self.floor_db + MARGIN_DB) / self.range_db).clamp(0.0, 1.0);
            *px = colormap(v);
        }
        self.head = (self.head + 1) % ROWS;
        self.version += 1;
    }

    /// Number of rows pushed so far.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Width, height and RGBA bytes; the newest row is at the top.
    pub fn rgba(&self) -> (usize, usize, Vec<u8>) {
        let mut out = Vec::with_capacity(ROWS * COLS * 4);
        for r in 0..ROWS {
            let src = (self.head + ROWS - 1 - r) % ROWS;
            for px in &self.pixels[src * COLS..(src + 1) * COLS] {
                out.extend_from_slice(px);
            }
        }
        (COLS, ROWS, out)
    }

    /// The RGBA bytes (`COLS * 4`) of the row pushed last (black before the first row).
    pub fn newest_row_rgba(&self) -> Vec<u8> {
        let src = (self.head + ROWS - 1) % ROWS;
        self.pixels[src * COLS..(src + 1) * COLS]
            .iter()
            .flat_map(|px| px.iter().copied())
            .collect()
    }

    /// Frequency of a column position (fractional columns allowed).
    pub fn col_to_hz(col: f32) -> f64 {
        (FIRST_BIN as f64 + f64::from(col)) * BIN_HZ
    }

    /// Column position of a frequency.
    pub fn hz_to_col(hz: f64) -> f32 {
        (hz / BIN_HZ - FIRST_BIN as f64) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_edges_of_a_span_in_hz() {
        for (name, from, to) in [("cw", 300.0, 1200.0), ("wide", 200.0, 2000.0)] {
            let (a, b) = span_hz(name);
            assert!((a - from).abs() < 1.0 && (b - to).abs() < 1.0, "{a} {b}");
        }
        let (a, b) = span_hz("full");
        assert!(a <= 200.0 && b >= 3500.0, "{a} {b}");
    }

    #[test]
    fn a_click_near_a_track_snaps_and_a_far_station_is_reported() {
        let tracks = [700.0, 1000.0];
        // within 30 Hz: the track (multiple of 5 Hz)
        assert_eq!(
            resolve_click(722.0, &tracks, 100.0),
            ClickTarget::Snapped(700.0)
        );
        assert_eq!(
            resolve_click(1013.0, &[1012.0], 100.0),
            ClickTarget::Snapped(1010.0)
        );
        // 31..=100 Hz from the track: inside the capture range, the click stays
        assert_eq!(
            resolve_click(760.0, &tracks, 100.0),
            ClickTarget::Plain(760.0)
        );
        // beyond the capture range but within three times it: the station is named
        assert_eq!(
            resolve_click(850.0, &[700.0], 100.0),
            ClickTarget::Far {
                station_hz: 700.0,
                click_hz: 850.0
            }
        );
        assert_eq!(resolve_click(850.0, &[700.0], 100.0).tune_hz(), 850.0);
        // farther than three captures, or no track: plain
        assert_eq!(
            resolve_click(1100.0, &[700.0], 100.0),
            ClickTarget::Plain(1100.0)
        );
        assert_eq!(
            resolve_click(1100.0, &[], 100.0),
            ClickTarget::Plain(1100.0)
        );
        // the snap never leaves the tuning range
        assert_eq!(
            resolve_click(210.0, &[190.0], 100.0),
            ClickTarget::Snapped(200.0)
        );
    }

    #[test]
    fn the_finder_confirms_a_steady_tone_after_the_warm_up() {
        let mut f = TrackFinder::new();
        let mut row = vec![1e-6f32; 513];
        row[90] = 1e-3; // 703 Hz
        for _ in 0..90 {
            f.push_row(&row);
        }
        assert!(f.tracks_hz().is_empty(), "no track during the warm-up");
        for _ in 0..40 {
            f.push_row(&row);
        }
        let t = f.tracks_hz();
        assert_eq!(t.len(), 1, "{t:?}");
        assert!((t[0] - 703.125).abs() < 8.0, "{t:?}");
        assert_eq!(f.resolve(720.0, 100.0), ClickTarget::Snapped(705.0));
        f.leave();
        f.clear();
        assert!(f.tracks_hz().is_empty() && f.blind_until == 0);
        f.push_row(&[1.0; 10]); // a short row is ignored
        assert_eq!(f.rows, 0);
    }

    #[test]
    fn the_tracks_go_with_the_dial_and_a_tone_that_is_gone_is_soon_not_heard() {
        let row = |bin: usize| {
            let mut row = vec![1e-6f32; 513];
            row[bin] = 1e-3;
            row
        };
        let near = |f: &[f64], hz: f64| f.len() == 1 && (f[0] - hz).abs() < 8.0;
        // the dial moves the tone from 703 to 1094 Hz, at once
        for told in [true, false] {
            let mut f = TrackFinder::new();
            (0..300).for_each(|_| f.push_row(&row(90)));
            assert!(near(&f.heard_hz(), 703.125));
            if told {
                f.shift(390.625);
                // a click there finds the station before the picture has heard it again
                assert!(near(&f.tracks_hz(), 1093.75));
                assert!(matches!(f.resolve(1080.0, 100.0), ClickTarget::Snapped(_)));
            }
            // 1.2 s until the turn is over, the rest for the average; without a word of the dial the old tone lasts 3 s longer
            (0..150).for_each(|_| f.push_row(&row(140)));
            let heard = f.heard_hz();
            assert!(near(&heard, 1093.75), "{told}: {heard:?}");
            assert_eq!(f.tracks_hz().len(), if told { 1 } else { 2 });
            f.leave();
            assert!(f.tracks_hz().is_empty() && f.heard_hz().is_empty());
        }
        let mut f = TrackFinder::new();
        (0..300).for_each(|_| f.push_row(&row(90)));
        f.shift(f64::NAN);
        f.shift(0.0);
        assert!(near(&f.tracks_hz(), 703.125) && f.blind_until == 0);
    }

    fn noise_row(level: f32) -> Vec<f32> {
        vec![level; 513]
    }

    #[test]
    fn hover_is_the_inverse_of_hz_to_frac() {
        for hz in [250.0, 600.0, 612.3, 1500.0, 3400.0] {
            let back = hover_freq(hz_to_frac(hz));
            assert!((back - hz).abs() < 1e-3, "{hz} -> {back}");
        }
        assert!(hover_freq(-1.0) < 210.0 && hover_freq(2.0) > 3490.0);
    }

    #[test]
    fn the_wheel_moves_ten_hertz_or_fifty_with_shift() {
        assert!((wheel_to_freq(600.0, 1.0, false) - 610.0).abs() < 1e-9);
        assert!((wheel_to_freq(600.0, -3.0, false) - 590.0).abs() < 1e-9);
        assert!((wheel_to_freq(600.0, 1.0, true) - 650.0).abs() < 1e-9);
        assert!((wheel_to_freq(600.0, -1.0, true) - 550.0).abs() < 1e-9);
        assert!((wheel_to_freq(600.0, 0.0, false) - 600.0).abs() < 1e-9);
        // the step of the operator: 5 Hz, and anything odd falls back to 10 Hz
        assert!((wheel_to_freq_by(600.0, 1.0, 5.0) - 605.0).abs() < 1e-9);
        assert!((wheel_to_freq_by(600.0, -2.0, 25.0) - 575.0).abs() < 1e-9);
        assert!((wheel_to_freq_by(600.0, 1.0, f64::NAN) - 610.0).abs() < 1e-9);
        assert!((wheel_to_freq_by(3499.0, 1.0, 50.0) - 3500.0).abs() < 1e-9);
        assert!((wheel_to_freq(3495.0, 1.0, true) - 3500.0).abs() < 1e-9);
        assert!((wheel_to_freq(205.0, -1.0, false) - 200.0).abs() < 1e-9);
        // the old 300-1500 Hz limits are inside the range now
        assert!((wheel_to_freq(1495.0, 1.0, true) - 1545.0).abs() < 1e-9);
        assert!((wheel_to_freq(305.0, -1.0, false) - 295.0).abs() < 1e-9);
    }

    #[test]
    fn meter_segments_follow_the_level() {
        assert_eq!(segments_for(-120.0), 0);
        assert_eq!(segments_for(-100.1), 0);
        assert_eq!(segments_for(-60.0), 1);
        assert_eq!(segments_for(-40.0), 2);
        assert_eq!(segments_for(-30.0), 2);
        assert_eq!(segments_for(-20.0), 3);
        assert_eq!(segments_for(-6.1), 3);
        assert_eq!(segments_for(-6.0), 4);
        assert_eq!(segments_for(0.0), 4);
        assert_eq!(segments_for(f32::NAN), 0);
    }

    #[test]
    fn overload_is_above_minus_one_dbfs() {
        assert!(!overloaded(-1.0));
        assert!(overloaded(-0.9));
        assert!(overloaded(0.0));
        assert!(!overloaded(-120.0));
        assert!(!overloaded(f32::NAN));
    }

    #[test]
    fn the_axis_starts_at_the_real_start_and_the_last_label_has_the_unit() {
        let t = axis_ticks();
        assert_eq!(t[0].1, "200");
        assert!(t[0].0 > 190.0 && t[0].0 < 215.0);
        let hz: Vec<f64> = t.iter().map(|x| x.0).collect();
        assert!(hz.windows(2).all(|w| w[1] > w[0]));
        assert_eq!(t[1].1, "500");
        assert!(t.last().unwrap().1.ends_with(" Hz"));
        assert!(t[..t.len() - 1].iter().all(|x| !x.1.contains("Hz")));
    }

    #[test]
    fn the_image_reaches_the_rtty_tones_above_3400_hz() {
        let top = Waterfall::col_to_hz(COLS as f32 - 1.0);
        assert!(top > 3950.0 && top <= 4000.0, "{top}");
        let first = Waterfall::col_to_hz(0.0);
        assert!(first > 195.0 && first < 215.0, "{first}");
        // the rows of the spectrum have 513 bins: all of them are used
        let mut w = Waterfall::new();
        w.push_row(&vec![1.0; 513]);
        w.push_row(&vec![1.0; 449]); // too short for the picture: ignored
        assert_eq!(w.version(), 1);
    }

    #[test]
    fn a_span_crops_the_picture_and_maps_both_ways() {
        // the whole band is the whole picture
        for name in ["full", "nonsense"] {
            let (a, b) = span_fracs(name);
            assert!(a.abs() < 1e-6 && (b - 1.0).abs() < 1e-6, "{name}");
        }
        for name in ["wide", "cw"] {
            let (a, b) = span_fracs(name);
            assert!(0.0 < a && a < b && b < 1.0, "{name}");
            // the edges map to the edges and a frequency inside lands inside
            assert!((span_to_image_frac(name, 0.0) - a).abs() < 1e-6);
            assert!((span_to_image_frac(name, 1.0) - b).abs() < 1e-6);
            let mid = if name == "cw" { 700.0 } else { 900.0 };
            let v = hz_to_span_frac(name, mid);
            assert!(v > 0.0 && v < 1.0, "{name} {v}");
            // the inverse of the mapping gives the frequency back
            let back = hover_freq(span_to_image_frac(name, v));
            assert!((back - mid).abs() < 0.5, "{name}: {back}");
        }
        // a tone outside the narrow span is outside the view
        assert!(hz_to_span_frac("cw", 2000.0) > 1.0);
        // the click is rounded as on the whole band
        let v = hz_to_span_frac("cw", 700.0);
        assert!((click_freq(span_to_image_frac("cw", v)) - 700.0).abs() < 1e-9);
    }

    #[test]
    fn rtty_widens_a_span_that_would_hide_the_tones() {
        let tones = Some((2125.0, 2295.0));
        // CW is left alone
        assert_eq!(span_for_tones("cw", None), "cw");
        // the tones of the usual 2210 Hz centre are above both presets: the whole band
        assert_eq!(span_for_tones("cw", tones), "full");
        assert_eq!(span_for_tones("wide", tones), "full");
        assert_eq!(span_for_tones("full", tones), "full");
        // a pair inside the wide span: the narrow one widens to it, the wide one stays
        let low = Some((1000.0, 1170.0));
        assert_eq!(span_for_tones("cw", low), "cw");
        let edge = Some((1100.0, 1270.0));
        assert_eq!(span_for_tones("cw", edge), "wide");
        assert_eq!(span_for_tones("wide", edge), "wide");
        // both tones are inside what is drawn, with a margin
        for name in SPAN_NAMES {
            let shown = span_for_tones(name, tones);
            let (a, b) = span_fracs(shown);
            assert!(hz_to_frac(2125.0) > a && hz_to_frac(2295.0) < b, "{name}");
        }
    }

    #[test]
    fn the_axis_of_a_span_has_its_own_ticks() {
        assert_eq!(axis_ticks_in("full"), axis_ticks());
        let cw = axis_ticks_in("cw");
        assert!((cw[0].0 - 300.0).abs() < 1e-9);
        assert_eq!(cw.last().map(|t| t.1.as_str()), Some("1200 Hz"));
        assert_eq!(cw.len(), 10);
        let wide = axis_ticks_in("wide");
        assert_eq!(wide.len(), 10);
        assert!(wide[..wide.len() - 1].iter().all(|t| !t.1.contains("Hz")));
        for name in ["wide", "cw"] {
            let hz: Vec<f64> = axis_ticks_in(name).iter().map(|t| t.0).collect();
            assert!(hz.windows(2).all(|w| w[1] > w[0]));
        }
    }

    #[test]
    fn the_range_changes_the_colours_and_is_limited() {
        let row = {
            let mut p = vec![1.0f32; 513];
            p[100] = 1000.0; // 30 dB above the floor
            p
        };
        let mut narrow = Waterfall::new();
        narrow.set_range_db(25.0);
        let mut wide = Waterfall::new();
        wide.set_range_db(70.0);
        for _ in 0..3 {
            narrow.push_row(&row);
            wide.push_row(&row);
        }
        let px = |w: &Waterfall| {
            let (_, _, rgba) = w.rgba();
            let col = 100 - 26;
            // the last pushed row is the newest: find a non-black pixel in that column
            (0..ROWS)
                .map(|r| {
                    rgba[(r * COLS + col) * 4..(r * COLS + col) * 4 + 3]
                        .iter()
                        .map(|&x| u32::from(x))
                        .sum::<u32>()
                })
                .max()
                .unwrap()
        };
        assert!(px(&narrow) > px(&wide), "a narrower range is brighter");
        let mut w = Waterfall::new();
        w.set_range_db(1000.0);
        assert_eq!(w.range_db, RANGE_DB_LIMITS.1);
        w.set_range_db(f32::NAN);
        assert_eq!(w.range_db, DEFAULT_RANGE_DB);
    }

    #[test]
    fn the_floor_ignores_the_rolloff_above_3500_hz() {
        // flat noise in the band the picture used to have, a much lower level above 3.5 kHz (the
        // anti-alias roll-off of the 8 kHz spectrum): the colours must be those of the narrow picture
        let mut flat = noise_row(1e-6);
        let mut rolled = noise_row(1e-6);
        for p in rolled.iter_mut().skip(FLOOR_LAST_BIN + 1) {
            *p = 1e-12;
        }
        flat[128] = 1e-3;
        rolled[128] = 1e-3;
        let (mut a, mut b) = (Waterfall::new(), Waterfall::new());
        a.push_row(&flat);
        b.push_row(&rolled);
        let (_, _, pa) = a.rgba();
        let (_, _, pb) = b.rgba();
        let upto = (FLOOR_LAST_BIN - FIRST_BIN + 1) * 4;
        assert_eq!(
            &pa[..upto],
            &pb[..upto],
            "the picture up to 3.5 kHz is the same"
        );
        assert_eq!(a.floor_db.to_bits(), b.floor_db.to_bits());
    }

    #[test]
    fn column_frequency_mapping() {
        assert!((Waterfall::col_to_hz(0.0) - 203.125).abs() < 1e-9);
        for c in [0.0f32, 1.0, 102.0, 250.5, 422.0] {
            let back = Waterfall::hz_to_col(Waterfall::col_to_hz(c));
            assert!((back - c).abs() < 1e-4, "{c} -> {back}");
        }
        assert_eq!(COLS, 486); // 203 Hz to 3992 Hz (was 423 columns up to 3500 Hz before K2)
    }

    #[test]
    fn colormap_key_points() {
        assert_eq!(colormap(0.0), [0, 0, 0, 255]);
        assert_eq!(colormap(1.0), [255, 255, 255, 255]);
        assert_eq!(colormap(0.5), [0, 200, 200, 255]);
        assert_eq!(colormap(0.25), [0, 0, 160, 255]);
        assert_eq!(colormap(0.75), [255, 255, 0, 255]);
        // out of range and NaN are clamped
        assert_eq!(colormap(-3.0), [0, 0, 0, 255]);
        assert_eq!(colormap(9.0), [255, 255, 255, 255]);
        assert_eq!(colormap(f32::NAN), [0, 0, 0, 255]);
    }

    #[test]
    fn colormap_interpolates_linearly() {
        let c = colormap(0.125);
        assert_eq!(c, [0, 0, 80, 255]);
    }

    #[test]
    fn strong_bin_shows_in_its_column() {
        let mut w = Waterfall::new();
        let mut row = noise_row(1e-6);
        row[128] = 1.0; // 1000 Hz
        w.push_row(&row);
        let (cols, _, px) = w.rgba();
        let b =
            |c: usize| u32::from(px[c * 4]) + u32::from(px[c * 4 + 1]) + u32::from(px[c * 4 + 2]);
        assert!(Waterfall::hz_to_col(1000.0) as usize == 102);
        for far in (0..cols).filter(|c| c.abs_diff(102) >= 10) {
            assert!(b(102) > b(far), "col {far}");
        }
    }

    #[test]
    fn history_keeps_256_rows_newest_on_top() {
        let mut w = Waterfall::new();
        for i in 0..300 {
            let mut row = noise_row(1e-6);
            // the bin moves with i so rows are distinguishable
            row[26 + (i % 400)] = 1.0;
            w.push_row(&row);
        }
        let (cols, rows, px) = w.rgba();
        assert_eq!((cols, rows), (COLS, ROWS));
        assert_eq!(px.len(), COLS * ROWS * 4);
        let bright = |r: usize| {
            (0..cols)
                .max_by_key(|&c| u32::from(px[(r * cols + c) * 4 + 1]))
                .unwrap()
        };
        assert_eq!(bright(0), 299);
        assert_eq!(bright(1), 298);
        assert_eq!(bright(255), 300 - 256);
        assert_eq!(w.version(), 300);
    }

    #[test]
    fn the_newest_row_is_the_first_row_of_the_image() {
        let mut w = Waterfall::new();
        assert!(w.newest_row_rgba().iter().step_by(4).all(|&b| b == 0));
        for i in 0..5 {
            let mut row = noise_row(1e-6);
            row[26 + 10 * i] = 1.0;
            w.push_row(&row);
        }
        let (_, _, image) = w.rgba();
        let newest = w.newest_row_rgba();
        assert_eq!(newest.len(), COLS * 4);
        assert_eq!(&image[..COLS * 4], &newest[..]);
    }

    #[test]
    fn short_rows_are_ignored() {
        let mut w = Waterfall::new();
        w.push_row(&[1.0; 10]);
        assert_eq!(w.version(), 0);
    }

    #[test]
    fn floor_follows_noise_level() {
        let mut w = Waterfall::new();
        for _ in 0..200 {
            w.push_row(&noise_row(1e-6));
        }
        for _ in 0..400 {
            w.push_row(&noise_row(1e-2));
        }
        // after the noise rose by 40 dB the floor has followed: plain noise is dark again
        let (_, _, px) = w.rgba();
        assert!(px[0] < 20 && px[1] < 20 && px[2] < 100);
    }

    #[test]
    fn a_click_outside_the_tuning_range_is_none() {
        assert_eq!(click_freq_in_range(hz_to_frac(2500.0)), Some(2500.0));
        assert_eq!(click_freq_in_range(0.0), Some(TUNE_MIN_HZ));
        assert_eq!(click_freq_in_range(hz_to_frac(3500.0)), Some(3500.0));
        assert_eq!(click_freq_in_range(hz_to_frac(3600.0)), None);
        assert_eq!(click_freq_in_range(1.0), None);
        assert!(outside_tune_range(3501.0) && outside_tune_range(199.0));
        assert!(!outside_tune_range(200.0) && !outside_tune_range(3500.0));
    }

    #[test]
    fn click_rounds_to_five_hz_and_clamps() {
        let f = click_freq(0.0);
        assert!((f - TUNE_MIN_HZ).abs() < 1e-9);
        assert!((click_freq(1.0) - TUNE_MAX_HZ).abs() < 1e-9);
        assert!((click_freq(hz_to_frac(2500.0)) - 2500.0).abs() < 1e-9);
        assert!((click_freq(hz_to_frac(702.0)) - 700.0).abs() < 1e-9);
        // the centre of the 1000 Hz column maps back to 1000 Hz
        assert!((click_freq(hz_to_frac(1000.0)) - 1000.0).abs() < 1e-9);
    }
}
