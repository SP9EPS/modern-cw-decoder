//! The waterfall for the page (T18.1): spectrum rows become ready-made RGBA rows, and the
//! arithmetic of tuning (click, wheel, axis) is the code of `cw_engine::waterfall` that the
//! desktop window uses. The page only draws.

use cw_engine::waterfall::{
    axis_ticks, click_freq, hover_freq, hz_to_frac, wheel_to_freq, wheel_to_freq_by, TrackFinder,
    Waterfall, COLS, ROWS,
};
use serde::Serialize;

/// Rows kept for the page when it does not collect them (older ones are dropped).
pub const MAX_PENDING_ROWS: usize = ROWS;

/// First and last spectrum bin of the picture (column `c` is bin `FIRST_BIN + c`), as `cw_engine::waterfall`.
const FIRST_BIN: usize = 26;
const LAST_BIN: usize = 511;

/// Spectrum rows turned into pixels (and dB values for the page), waiting for the page.
#[derive(Debug, Default)]
pub struct SpectrumRows {
    wf: Waterfall,
    finder: TrackFinder,
    pending: Vec<u8>,
    pending_db: Vec<u8>,
    /// The time of the middle of each row of `pending_db`, stream seconds.
    pending_times: Vec<f64>,
    /// The sound that each of these rows brought (FUNC8).
    pending_sound: Vec<Vec<f32>>,
}

impl SpectrumRows {
    /// Adds one spectrum row (513 linear power bins) whose middle is at the stream time `time_s`; a short row is ignored.
    pub fn push(&mut self, power: &[f32], time_s: f64) {
        self.finder.push_row(power);
        let before = self.wf.version();
        self.wf.push_row(power);
        if self.wf.version() == before {
            return;
        }
        self.pending.extend(self.wf.newest_row_rgba());
        let max = MAX_PENDING_ROWS * COLS * 4;
        if self.pending.len() > max {
            let cut = self.pending.len() - max;
            self.pending.drain(..cut);
        }
        // the same bins in dB, for the page's own colours (T39.3); the engine's picture is not changed by it
        for &p in &power[FIRST_BIN..=LAST_BIN] {
            let db = 10.0 * (p.max(0.0) + 1e-12).log10();
            self.pending_db.extend_from_slice(&db.to_le_bytes());
        }
        let max_db = MAX_PENDING_ROWS * COLS * 4;
        if self.pending_db.len() > max_db {
            let cut = self.pending_db.len() - max_db;
            self.pending_db.drain(..cut);
        }
        if self.pending_times.len() >= MAX_PENDING_ROWS {
            self.pending_times.remove(0);
        }
        self.pending_times.push(time_s);
    }

    /// Adds the sound that the row just pushed has brought (`EngineEvent::Spectrum`), for the zoomed picture (FUNC8).
    pub fn push_sound(&mut self, sound: &[f32]) {
        if self.pending_sound.len() >= MAX_PENDING_ROWS {
            self.pending_sound.remove(0);
        }
        self.pending_sound.push(sound.to_vec());
    }

    /// The sound of the rows since the last call, oldest first.
    pub fn take_sound(&mut self) -> Vec<Vec<f32>> {
        std::mem::take(&mut self.pending_sound)
    }

    /// The times of the rows of [`SpectrumRows::take_db`] since the last call, stream seconds (FUNC6.2): the letters find their place on the
    /// picture by them.
    pub fn take_times(&mut self) -> Vec<f64> {
        std::mem::take(&mut self.pending_times)
    }

    /// The dB values of the picture's bins since the last call: `COLS` little-endian `f32` per row, oldest first.
    pub fn take_db(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.pending_db)
    }

    /// The RGBA rows since the last call, oldest first, `COLS * 4` bytes per row.
    pub fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.pending)
    }

    /// The tones moved by `delta_hz` ([`TrackFinder::shift`]).
    pub fn shift(&mut self, delta_hz: f64) {
        self.finder.shift(delta_hz);
    }

    /// The radio is somewhere else ([`TrackFinder::leave`]).
    pub fn leave(&mut self) {
        self.finder.leave();
    }

    /// Frequencies (Hz) of the tracks that are heard now, ascending ([`TrackFinder::heard_hz`]): the words beside the traces keep clear of them.
    pub fn heard_freqs(&self) -> Vec<f64> {
        self.finder.heard_hz()
    }

    /// A clear keyed signal somewhere else than at the tone of the decoder ([`TrackFinder::elsewhere`]): its tone, Hz.
    pub fn elsewhere(&mut self, tone_hz: f64, reach_hz: f64, shown: (f64, f64)) -> Option<f64> {
        self.finder.elsewhere(tone_hz, reach_hz, shown)
    }

    /// Frequencies (Hz) of the confirmed tracks seen in the rows so far, ascending (T39.67): the page snaps a click to one.
    pub fn track_freqs(&self) -> Vec<f64> {
        self.finder.tracks_hz()
    }

    /// The dynamic range of the colour scale, dB (limited to the range of the desktop setting).
    pub fn set_contrast_db(&mut self, db: f32) {
        self.wf.set_range_db(db);
    }
}

#[derive(Serialize)]
struct Tick {
    hz: f64,
    label: String,
    frac: f32,
}

#[derive(Serialize)]
struct Geometry {
    cols: usize,
    /// `frac = frac_at_zero + hz * frac_per_hz` (the image is linear in frequency).
    frac_at_zero: f64,
    frac_per_hz: f64,
    /// `hz = hz_at_left + frac * hz_span` for a position as a fraction of the width.
    hz_at_left: f64,
    hz_span: f64,
    tune_min_hz: f64,
    tune_max_hz: f64,
    axis: Vec<Tick>,
}

/// The geometry of the image as JSON: how many columns, the linear map between frequency and
/// position, and the ticks of the axis (the real start, then every 500 Hz).
pub fn geometry_json() -> String {
    let f0 = f64::from(hz_to_frac(0.0));
    let f1 = f64::from(hz_to_frac(1000.0));
    let left = hover_freq(0.0);
    let g = Geometry {
        cols: COLS,
        frac_at_zero: f0,
        frac_per_hz: (f1 - f0) / 1000.0,
        hz_at_left: left,
        hz_span: hover_freq(1.0) - left,
        tune_min_hz: cw_engine::waterfall::TUNE_MIN_HZ,
        tune_max_hz: cw_engine::waterfall::TUNE_MAX_HZ,
        axis: axis_ticks()
            .into_iter()
            .map(|(hz, label)| Tick {
                hz,
                label,
                frac: hz_to_frac(hz),
            })
            .collect(),
    };
    serde_json::to_string(&g).unwrap_or_else(|_| "{}".to_string())
}

/// The tuning frequency of a click at `frac` (fraction of the width): multiple of 5 Hz in 200-3500 Hz.
pub fn click_frequency(frac: f32) -> f64 {
    click_freq(frac)
}

/// The tuning after one wheel notch (`delta` > 0 is up): 10 Hz, 50 Hz with Shift.
pub fn wheel_frequency(freq_hz: f64, delta: f32, shift: bool) -> f64 {
    wheel_to_freq(freq_hz, delta, shift)
}

/// The tuning after one wheel notch with the operator's step, Hz (`delta` > 0 is up).
pub fn wheel_frequency_by(freq_hz: f64, delta: f32, step_hz: f64) -> f64 {
    wheel_to_freq_by(freq_hz, delta, step_hz)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(bin: Option<usize>) -> Vec<f32> {
        let mut p = vec![1e-6f32; 513];
        if let Some(b) = bin {
            p[b] = 1e-3; // 30 dB above the floor
        }
        p
    }

    #[test]
    fn a_flat_row_is_dark_blue_and_a_strong_bin_is_yellow_in_its_column() {
        let mut s = SpectrumRows::default();
        s.push(&row(None), 0.0);
        let flat = s.take();
        assert_eq!(flat.len(), COLS * 4);
        // the floor is the median: 5 dB margin over a 45 dB range = 0.111 of the scale
        assert!(
            flat.chunks(4).all(|p| p == [0, 0, 71, 255]),
            "{:?}",
            &flat[..8]
        );
        // bin 128 (1000 Hz): (30 + 5) / 45 = 0.778 -> 255, 255, 28
        s.push(&row(Some(128)), 0.0);
        let hot = s.take();
        let col = 128 - 26;
        assert_eq!(&hot[col * 4..col * 4 + 4], [255, 255, 28, 255]);
        assert_eq!(&hot[(col + 1) * 4..(col + 1) * 4 + 4], [0, 0, 71, 255]);
        assert!(s.take().is_empty(), "rows are handed out once");
    }

    #[test]
    fn short_rows_make_no_pixels_and_old_rows_are_dropped() {
        let mut s = SpectrumRows::default();
        s.push(&[1.0; 10], 0.0);
        assert!(s.take().is_empty());
        for _ in 0..MAX_PENDING_ROWS + 20 {
            s.push(&row(None), 0.0);
        }
        assert_eq!(s.take().len(), MAX_PENDING_ROWS * COLS * 4);
    }

    #[test]
    fn a_steady_tone_becomes_a_track_the_page_can_snap_to() {
        let mut s = SpectrumRows::default();
        for _ in 0..140 {
            s.push(&row(Some(90)), 0.0);
        }
        let t = s.track_freqs();
        assert_eq!(t.len(), 1, "{t:?}");
        assert!((t[0] - 703.125).abs() < 8.0, "{t:?}");
    }

    #[test]
    fn contrast_changes_the_colours() {
        let (mut narrow, mut wide) = (SpectrumRows::default(), SpectrumRows::default());
        narrow.set_contrast_db(25.0);
        wide.set_contrast_db(70.0);
        narrow.push(&row(Some(128)), 0.0);
        wide.push(&row(Some(128)), 0.0);
        let (a, b) = (narrow.take(), wide.take());
        let col = (128 - 26) * 4;
        let sum = |x: &[u8]| u32::from(x[col]) + u32::from(x[col + 1]) + u32::from(x[col + 2]);
        assert!(sum(&a) > sum(&b));
    }

    #[test]
    fn the_db_rows_hold_the_picture_bins_and_are_handed_out_once() {
        let mut s = SpectrumRows::default();
        s.push(&row(Some(128)), 0.0);
        let db = s.take_db();
        assert_eq!(db.len(), COLS * 4);
        let at =
            |i: usize| f32::from_le_bytes([db[i * 4], db[i * 4 + 1], db[i * 4 + 2], db[i * 4 + 3]]);
        // the floor bin is -50 dB (1e-6), the bin of 1000 Hz 30 dB more
        assert!((at(0) + 60.0).abs() < 1e-3, "{}", at(0));
        assert!((at(128 - 26) + 30.0).abs() < 1e-2, "{}", at(128 - 26));
        assert!(s.take_db().is_empty(), "handed out once");
        // a short row adds nothing
        s.push(&[1.0; 10], 0.0);
        assert!(s.take_db().is_empty());
    }

    #[test]
    fn every_row_of_the_picture_comes_with_its_time() {
        let mut s = SpectrumRows::default();
        s.push(&row(None), 0.016);
        s.push(&[1.0; 10], 0.030);
        s.push(&row(None), 0.048);
        assert_eq!(s.take_times(), [0.016, 0.048], "a short row has none");
        assert!(s.take_times().is_empty(), "handed out once");
        s.take_db();
        // the rows nobody takes are dropped with their times
        for k in 0..MAX_PENDING_ROWS + 3 {
            s.push(&row(None), k as f64);
        }
        let (rows, times) = (s.take_db().len() / (COLS * 4), s.take_times());
        assert_eq!((rows, times.len()), (MAX_PENDING_ROWS, MAX_PENDING_ROWS));
        assert_eq!(times[0], 3.0);
    }

    #[test]
    fn geometry_is_linear_and_matches_the_desktop_mapping() {
        let g: serde_json::Value = serde_json::from_str(&geometry_json()).unwrap();
        assert_eq!(g["cols"], COLS);
        let (a, b) = (
            g["frac_at_zero"].as_f64().unwrap(),
            g["frac_per_hz"].as_f64().unwrap(),
        );
        for hz in [250.0, 600.0, 1500.0, 3400.0] {
            let want = f64::from(hz_to_frac(hz));
            assert!((a + b * hz - want).abs() < 1e-4, "{hz}");
        }
        let (l, span) = (
            g["hz_at_left"].as_f64().unwrap(),
            g["hz_span"].as_f64().unwrap(),
        );
        assert!((l + 0.5 * span - hover_freq(0.5)).abs() < 1e-6);
        let axis = g["axis"].as_array().unwrap();
        assert_eq!(axis[0]["label"], "200");
        assert!(axis.last().unwrap()["label"]
            .as_str()
            .unwrap()
            .ends_with(" Hz"));
    }

    #[test]
    fn click_and_wheel_follow_the_desktop_rules() {
        let g: serde_json::Value = serde_json::from_str(&geometry_json()).unwrap();
        let (a, b) = (
            g["frac_at_zero"].as_f64().unwrap(),
            g["frac_per_hz"].as_f64().unwrap(),
        );
        let frac = (a + b * 800.0) as f32;
        assert!((click_frequency(frac) - 800.0).abs() < 1e-9);
        assert!((wheel_frequency(600.0, 1.0, false) - 610.0).abs() < 1e-9);
        assert!((wheel_frequency(600.0, -1.0, true) - 550.0).abs() < 1e-9);
        assert!((wheel_frequency(3495.0, 1.0, true) - 3500.0).abs() < 1e-9);
        assert!((wheel_frequency(1495.0, 1.0, true) - 1545.0).abs() < 1e-9);
        assert!((wheel_frequency_by(600.0, 1.0, 5.0) - 605.0).abs() < 1e-9);
        assert!((wheel_frequency_by(600.0, -1.0, 25.0) - 575.0).abs() < 1e-9);
    }
}
