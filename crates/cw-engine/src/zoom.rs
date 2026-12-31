//! Zooming and moving the ordinary waterfall (FUNC8, SPEC §36): the piece of the band that is seen ([`View`]), the finer spectrum of it
//! ([`Zoomer`]) and the sound the past of the picture is made anew from ([`Sound`]). Pure logic, the same for the program and the page. The page
//! answers a gesture before its worker could, so `web/zoom.js` has the arithmetic of [`View`] and [`Piece`] once more; the vectors of
//! `testdata/ui/zoom-vectors.json` hold both to the same numbers.

use crate::waterfall::{
    axis_ticks_in, hover_freq, hz_to_frac, span_for_tones, span_fracs, COLS, FIRST_BIN, LAST_BIN,
    SPAN_NAMES,
};
use cw_dsp::spectrum::{SpectrumAnalyzer, SPEC_FFT};
use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::f64::consts::PI;
use std::sync::Arc;

type C32 = Complex<f32>;

/// The narrowest view, Hz.
pub const MIN_SPAN_HZ: f64 = 100.0;
/// The widest view that is drawn from the finer spectrum, Hz.
pub const FINE_MAX_HZ: f64 = 2000.0;
/// One press of a button or a key makes the view so many times narrower or wider.
pub const ZOOM_STEP: f64 = 1.5;
/// One press of a key moves the view by this part of its width.
pub const PAN_PART: f64 = 0.2;
/// The width of the view after "zoom in here", Hz.
pub const HERE_HZ: f64 = 200.0;
/// A tone that is tuned to stays this part of the width away from the edges of a zoomed view.
pub const FOLLOW_PART: f64 = 0.1;
/// So long after the last movement of the pointer over a picture its view does not go with a station that drifts, s.
pub const REST_S: f64 = 1.0;
/// The step of a click in the picture, Hz: the tone that is heard after it may stand so far from it.
const CLICK_STEP_HZ: f64 = 5.0;
/// An RTTY tone stays this far from the edges of a view, Hz (as in `span_for_tones`).
pub const TONE_MARGIN_HZ: f64 = 30.0;
/// The edges of the picture of the whole band, Hz.
pub const BAND_HZ: (f64, f64) = (199.21875, 3996.09375);

/// How far a view may go: the edges of a picture and the narrowest view of it, Hz. The arithmetic of every zoomed picture is here once: the ordinary
/// waterfall has the limits [`AUDIO`], the picture of the band mode those of its stream.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// The lower edge of the picture, Hz.
    pub lo: f64,
    /// The upper edge of the picture, Hz.
    pub hi: f64,
    /// The narrowest view, Hz.
    pub least: f64,
}

/// The limits of the ordinary waterfall.
pub const AUDIO: Limits = Limits {
    lo: BAND_HZ.0,
    hi: BAND_HZ.1,
    least: MIN_SPAN_HZ,
};

impl Limits {
    /// The view of the whole picture.
    pub fn whole(self) -> View {
        View {
            lo: self.lo,
            hi: self.hi,
        }
    }

    /// The width a view can have that was asked to be `width` wide, Hz: a picture narrower than the narrowest view is seen whole.
    fn width(self, width: f64) -> f64 {
        let whole = self.hi - self.lo;
        width.clamp(self.least.min(whole), whole)
    }

    /// The view between two frequencies, kept inside and at least `least` wide (about its middle).
    pub fn view(self, lo: f64, hi: f64) -> View {
        if !(lo.is_finite() && hi.is_finite()) {
            return self.whole();
        }
        let (b0, b1) = (self.lo, self.hi);
        let w = self.width(hi - lo);
        let lo = if w == hi - lo {
            lo
        } else {
            (lo + hi - w) / 2.0
        };
        if lo <= b0 {
            View { lo: b0, hi: b0 + w }
        } else if lo + w >= b1 {
            View { lo: b1 - w, hi: b1 }
        } else {
            View { lo, hi: lo + w }
        }
    }

    /// `view` `times` as wide (below 1: closer), with the frequency `about_hz` at the place where it was, as far as the limits allow.
    pub fn zoom(self, view: View, about_hz: f64, times: f64) -> View {
        let was = view.width();
        let w = self.width(was * times);
        let lo = about_hz - (about_hz - view.lo) / was * w;
        self.view(lo, lo + w)
    }

    /// `view` moved by `by_hz` (up: positive); it stops at the edge and keeps its width.
    pub fn pan(self, view: View, by_hz: f64) -> View {
        self.view(view.lo + by_hz, view.hi + by_hz)
    }

    /// A view `width` Hz wide with `hz` in the middle, as far as the limits allow.
    pub fn around(self, hz: f64, width: f64) -> View {
        self.view(hz - width / 2.0, hz + width / 2.0)
    }

    /// `view` moved just so far that `hz` is [`FOLLOW_PART`] of the width away from the edge.
    pub fn follow(self, view: View, hz: f64) -> View {
        let m = FOLLOW_PART * view.width();
        if hz < view.lo + m {
            self.pan(view, hz - m - view.lo)
        } else if hz > view.hi - m {
            self.pan(view, hz + m - view.hi)
        } else {
            view
        }
    }

    /// What [`View::drift`] says, within these limits.
    pub fn drift(self, view: View, was: f64, now: f64, clicked: Option<f64>) -> View {
        let near = FOLLOW_PART * view.width();
        // the place where `follow` puts the tone is not in the last part, whatever the rounding
        let from_edge = |hz: f64| (hz - view.lo).min(view.hi - hz) + 1e-6;
        let at_edge = clicked.is_some_and(|hz| from_edge(hz) < near + CLICK_STEP_HZ);
        let from = if at_edge { 0.0 } else { near };
        let enters = |d: f64| from_edge(was) >= d && from_edge(now) < d;
        if enters(from) || enters(0.0) {
            self.follow(view, now)
        } else {
            view
        }
    }
}

/// How a zoomed view goes with the station that is heard when that drifts ([`Limits::drift`]) without taking the picture away from under the pointer: it
/// waits while a button or a finger is held on the picture and [`REST_S`] after the last movement of the pointer over it. A station that leaves the
/// picture during that second is followed at once, one that left it during the hold at its end. The page has the same in `Follower` of `web/zoom.js`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Follower {
    /// The channel of the station and its tone when the view went with it last, Hz: it does not change while the view waits.
    station: Option<(u32, f64)>,
    held: bool,
    /// The last movement, s.
    moved_s: Option<f64>,
}

impl Follower {
    /// What the pointer does on the picture at `now_s`: a button or a finger is `held` there, it `moved` or turned the wheel.
    pub fn pointer(&mut self, now_s: f64, held: bool, moved: bool) {
        self.held = held;
        if moved {
            self.moved_s = Some(now_s);
        }
    }

    /// The picture is not on the screen any more, so nothing is held on it.
    pub fn let_go(&mut self) {
        self.held = false;
    }

    fn rests(&self, now_s: f64) -> bool {
        self.moved_s
            .is_none_or(|t| !(0.0..REST_S).contains(&(now_s - t)))
    }

    /// The station that is `heard` (channel, Hz) when the view does not go with it: no picture is zoomed, or a step of the tuning moves the view. A view
    /// that waits keeps the place from which it will go on.
    pub fn see(&mut self, zoomed: bool, now_s: f64, heard: Option<(u32, f64)>) {
        let same = self.station.map(|s| s.0) == heard.map(|h| h.0);
        let waits = self.held || !self.rests(now_s);
        if !(zoomed && same && waits) {
            self.station = heard;
        }
    }

    /// The view after the station that is `heard` was looked at; `clicked` as in [`View::drift`].
    pub fn go(
        &mut self,
        limits: Limits,
        view: View,
        now_s: f64,
        heard: Option<(u32, f64)>,
        clicked: Option<f64>,
    ) -> View {
        let (Some((a, was)), Some((b, now))) = (self.station, heard) else {
            self.station = heard;
            return view;
        };
        if a != b {
            self.station = heard;
            return view;
        }
        let rests = self.rests(now_s);
        if self.held || (!rests && (view.lo..=view.hi).contains(&now)) {
            return view;
        }
        let next = limits.drift(view, was, now, clicked);
        if rests || next != view {
            self.station = heard;
        }
        next
    }
}

/// The piece of the band that is seen: two frequencies, Hz. The three spans of the setting are views too, and give the numbers they always gave.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// The lower edge, Hz.
    pub lo: f64,
    /// The upper edge, Hz.
    pub hi: f64,
}

impl View {
    /// The view between two frequencies, kept in the band and at least [`MIN_SPAN_HZ`] wide (about its middle).
    pub fn new(lo: f64, hi: f64) -> View {
        AUDIO.view(lo, hi)
    }

    /// The view of a span of the setting ([`SPAN_NAMES`]); an unknown name gives the whole band.
    pub fn span(name: &str) -> View {
        let (lo, hi) = match name {
            "wide" => (200.0, 2000.0),
            "cw" => (300.0, 1200.0),
            _ => BAND_HZ,
        };
        View { lo, hi }
    }

    /// The name of the span that this view is, `None` when it is another piece of the band.
    pub fn name(self) -> Option<&'static str> {
        SPAN_NAMES.into_iter().find(|n| {
            let v = View::span(n);
            (v.lo - self.lo).abs() < 0.01 && (v.hi - self.hi).abs() < 0.01
        })
    }

    /// The width, Hz.
    pub fn width(self) -> f64 {
        self.hi - self.lo
    }

    /// The edges as parts of the picture of the whole band.
    pub fn fracs(self) -> (f32, f32) {
        match self.name() {
            Some(n) => span_fracs(n),
            None => (hz_to_frac(self.lo), hz_to_frac(self.hi)),
        }
    }

    /// The place `frac` of the view (0: lower edge, 1: upper edge) as a part of the picture of the whole band.
    pub fn image_frac(self, frac: f32) -> f32 {
        let (a, b) = self.fracs();
        a + frac.clamp(0.0, 1.0) * (b - a)
    }

    /// The frequency at the place `frac` of the view, Hz.
    pub fn hz_at(self, frac: f32) -> f64 {
        hover_freq(self.image_frac(frac))
    }

    /// The place of a frequency in the view; outside 0..=1 when it is not seen.
    pub fn frac_of(self, hz: f64) -> f32 {
        let (a, b) = self.fracs();
        (hz_to_frac(hz) - a) / (b - a)
    }

    /// The view `times` as wide (below 1: closer), with the frequency `about_hz` at the place where it was, as far as the band allows.
    pub fn zoom(self, about_hz: f64, times: f64) -> View {
        AUDIO.zoom(self, about_hz, times)
    }

    /// The view moved by `by_hz` (up: positive); it stops at the edge of the band and keeps its width.
    pub fn pan(self, by_hz: f64) -> View {
        AUDIO.pan(self, by_hz)
    }

    /// A view `width` Hz wide with `hz` in the middle, as far as the band allows.
    pub fn around(hz: f64, width: f64) -> View {
        AUDIO.around(hz, width)
    }

    /// The view after the operator has tuned to `hz`: moved just so far that the tone is [`FOLLOW_PART`] of the width away from the edge.
    pub fn follow(self, hz: f64) -> View {
        AUDIO.follow(self, hz)
    }

    /// [`View::follow`] for a tone that went from `from` to `hz`: a step away from the edge moves nothing, however near the edge the tone still is.
    pub fn follow_from(self, from: f64, hz: f64) -> View {
        let inside = (self.lo..=self.hi).contains(&hz);
        let away = if hz < from {
            hz >= self.lo + FOLLOW_PART * self.width()
        } else {
            hz <= self.hi - FOLLOW_PART * self.width()
        };
        if inside && away {
            self
        } else {
            self.follow(hz)
        }
    }

    /// [`View::follow`] for a tone that went from `was` to `now` by itself: the view goes with it when it enters the last [`FOLLOW_PART`] of the
    /// width. A tone that is there already, because the operator put it there, takes the view along only when it leaves it; `clicked` is the tuning of
    /// a click that still holds: near a click at the edge nothing else moves the view either.
    pub fn drift(self, was: f64, now: f64, clicked: Option<f64>) -> View {
        AUDIO.drift(self, was, now, clicked)
    }

    /// The view that is drawn when RTTY listens to two tones: it holds both with [`TONE_MARGIN_HZ`] to spare. A span of the setting gives way to the next
    /// wider one, as always; any other view is moved, and made wider only when it is too narrow. `None` (CW) changes nothing.
    pub fn holding(self, tones_hz: Option<(f64, f64)>) -> View {
        let Some((a, b)) = tones_hz else {
            return self;
        };
        if let Some(n) = self.name() {
            return View::span(span_for_tones(n, tones_hz));
        }
        let (lo, hi) = (a.min(b) - TONE_MARGIN_HZ, a.max(b) + TONE_MARGIN_HZ);
        if hi - lo > self.width() {
            View::new(lo, hi)
        } else if lo < self.lo {
            self.pan(lo - self.lo)
        } else if hi > self.hi {
            self.pan(hi - self.hi)
        } else {
            self
        }
    }

    /// The narrowest view there is, Hz: [`MIN_SPAN_HZ`], or as much as the two tones of RTTY need ([`View::holding`]).
    pub fn narrowest(tones_hz: Option<(f64, f64)>) -> f64 {
        let pair = tones_hz.map_or(0.0, |(a, b)| (b - a).abs() + 2.0 * TONE_MARGIN_HZ);
        pair.max(MIN_SPAN_HZ)
    }

    /// Whether the picture of this view is drawn from the finer spectrum: every view up to [`FINE_MAX_HZ`] that is not a span of the setting.
    pub fn fine(self) -> bool {
        self.name().is_none() && self.width() <= FINE_MAX_HZ
    }

    /// The smallest round step, Hz, that leaves at least `gap_px` between two ticks of an axis `px` long.
    pub fn tick_step(self, px: f64, gap_px: f64) -> f64 {
        [5.0, 10.0, 20.0, 25.0, 50.0, 100.0, 200.0, 250.0, 500.0]
            .into_iter()
            .find(|s| s / self.width() * px >= gap_px)
            .unwrap_or(1000.0)
    }

    /// The ticks of the axis, `px` long, with at least `gap_px` between two: the usual ones for a span of the setting, else the smallest round step that
    /// leaves the gap. The last one has the unit.
    pub fn ticks(self, px: f64, gap_px: f64) -> Vec<(f64, String)> {
        if let Some(n) = self.name() {
            return axis_ticks_in(n);
        }
        let step = self.tick_step(px, gap_px);
        let first = (self.lo / step - 1e-9).ceil() as i64;
        let last = (self.hi / step + 1e-9).floor() as i64;
        (first..=last)
            .map(|k| {
                let hz = k as f64 * step;
                (hz, format!("{hz:.0}{}", if k == last { " Hz" } else { "" }))
            })
            .collect()
    }
}

/// The decimals of a frequency in kHz beside ticks `step_hz` apart, so that no two neighbours read the same and equal steps look equal (a step of
/// 250 Hz with one decimal reads .3, .6, .8).
pub fn khz_decimals(step_hz: f64) -> usize {
    if step_hz >= 1000.0 {
        1
    } else if step_hz % 10.0 == 0.0 {
        2
    } else {
        3
    }
}

/// `hz` in kHz with so many decimals (1 to 3), a half always upwards: neighbours a step of [`khz_decimals`] apart never get the same text, which the
/// rounding of a decimal fraction does not promise.
pub fn khz_fixed(hz: f64, decimals: usize) -> String {
    let unit = 10f64.powi(3 - decimals.clamp(1, 3) as i32);
    format!(
        "{:.*}",
        decimals.clamp(1, 3),
        (hz / unit + 0.5).floor() * unit / 1000.0
    )
}

/// How many times as wide the view gets for one event of the wheel with `Ctrl` that turned by `points` (up: closer): the notch of a mouse gives a
/// hundred points at once, two fingers a few. More points never zoom less.
pub fn wheel_times(points: f64) -> f64 {
    let p = points.abs();
    let by = (0.01 * p).min(0.22).max(0.0022 * p);
    (-by.copysign(points)).exp().clamp(0.5, 2.0)
}

/// Samples between two rows of the spectrum, and of one block of the kept sound.
pub const BLOCK: usize = 256;
/// Blocks of the kept sound: the longest picture (256 columns, one a second, 8000 rows) and the ends of the windows.
pub const SOUND_BLOCKS: usize = 8192;
/// Samples that the first row of a stream brings; every later one brings [`BLOCK`].
const FIRST_ROW: usize = 1024;
/// Blocks of the window of one row of today's spectrum: the row `no` is made of the blocks `no-3 ..= no`.
const ROW_BLOCKS: u64 = (FIRST_ROW / BLOCK) as u64;
/// The most rows of one column of the past that [`Zoomer::plain`] makes.
pub const PLAIN_ROWS_MAX: u32 = 64;

/// The sound of the picture (8 kHz), the newest [`SOUND_BLOCKS`] blocks: about 262 s in 4.3 MB. Each block is kept in 16 bits with its own scale, so that
/// neither a loud nor a faint sound loses anything a picture could show.
#[derive(Clone, Debug, Default)]
pub struct Sound {
    data: Vec<i16>,
    scale: Vec<f32>,
    /// The stream a block belongs to: a new session, another source or a turned dial begin a new one.
    take: Vec<u32>,
    /// Whether an engine began with this block: no row of the past reaches from the sound of one engine into that of another.
    begins: Vec<bool>,
    now: u32,
    end: u64,
}

impl Sound {
    /// Adds the sound that a row of the spectrum brought (`EngineEvent::Spectrum::sound`); 1024 samples begin a new stream. The number of the row, by
    /// which its finer picture is asked for; rows in a row have numbers in a row. The memory is taken at the first call, once.
    pub fn push(&mut self, sound: &[f32]) -> u64 {
        if self.data.is_empty() {
            self.data = vec![0; SOUND_BLOCKS * BLOCK];
            self.scale = vec![0.0; SOUND_BLOCKS];
            self.take = vec![0; SOUND_BLOCKS];
            self.begins = vec![false; SOUND_BLOCKS];
        }
        let mut first = sound.len() >= FIRST_ROW;
        if first {
            self.now += 1;
        }
        for x in sound.as_chunks::<BLOCK>().0 {
            let k = (self.end % SOUND_BLOCKS as u64) as usize;
            let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            let scale = peak / 32767.0;
            let by = if peak > 1e-30 { 1.0 / scale } else { 0.0 };
            for (q, v) in self.data[k * BLOCK..].iter_mut().zip(x) {
                *q = (v * by).round() as i16;
            }
            self.scale[k] = scale;
            self.take[k] = self.now;
            self.begins[k] = std::mem::take(&mut first);
            self.end += 1;
        }
        self.end
    }

    /// Begins a new stream that keeps the newest four blocks, the sound of the newest row: the band under the picture has moved, and the rows of
    /// before must not reach over it, nor the new ones back.
    pub fn cut(&mut self) {
        self.now += 1;
        for i in 1..=self.end.min((FIRST_ROW / BLOCK) as u64) {
            self.take[((self.end - i) % SOUND_BLOCKS as u64) as usize] = self.now;
        }
    }

    /// The number of the newest row.
    pub fn newest(&self) -> u64 {
        self.end
    }

    /// Whether the sound of the row `no` is still kept.
    pub fn has(&self, no: u64) -> bool {
        no > 0 && no <= self.end && self.end - no + (WINDOW_BLOCKS as u64) < SOUND_BLOCKS as u64
    }

    /// Bytes of the kept sound.
    pub fn bytes(&self) -> usize {
        self.data.capacity() * 2
            + self.scale.capacity() * 4
            + self.take.capacity() * 4
            + self.begins.capacity()
    }

    /// Whether the row `no` can be made with `rows` rows ending in it: the sound of all of them is kept.
    pub fn has_rows(&self, no: u64, rows: u32) -> bool {
        let Some(oldest) = no.checked_sub(u64::from(rows) + ROW_BLOCKS - 2) else {
            return false;
        };
        rows > 0 && rows <= PLAIN_ROWS_MAX && self.holds(oldest) && no <= self.end
    }

    /// Whether the block `no` is kept.
    fn holds(&self, no: u64) -> bool {
        no > 0 && no <= self.end && self.end - no < SOUND_BLOCKS as u64
    }

    /// The window of the row `no` as it was heard, whatever its stream (a dial that was turned); false when it reaches from one engine into another or
    /// a block of it is not kept.
    fn window(&self, no: u64, out: &mut [f32; SPEC_FFT]) -> bool {
        let Some(first) = no.checked_sub(ROW_BLOCKS - 1) else {
            return false;
        };
        if !self.holds(first) || !self.holds(no) {
            return false;
        }
        for (b, x) in (first..=no).zip(out.as_chunks_mut::<BLOCK>().0) {
            let k = ((b - 1) % SOUND_BLOCKS as u64) as usize;
            if b > first && self.begins[k] {
                return false;
            }
            for (x, q) in x.iter_mut().zip(&self.data[k * BLOCK..(k + 1) * BLOCK]) {
                *x = f32::from(*q) * self.scale[k];
            }
        }
        true
    }

    /// The block with the number `no` (from 1) as sound, if it is kept and belongs to the stream `take`.
    fn block(&self, no: u64, take: u32) -> Option<(&[i16], f32)> {
        if no == 0 || no > self.end || self.end - no >= SOUND_BLOCKS as u64 {
            return None;
        }
        let k = ((no - 1) % SOUND_BLOCKS as u64) as usize;
        (self.take[k] == take).then(|| (&self.data[k * BLOCK..(k + 1) * BLOCK], self.scale[k]))
    }

    fn take_of(&self, no: u64) -> u32 {
        self.take[((no.max(1) - 1) % SOUND_BLOCKS as u64) as usize]
    }
}

/// Points of the short transform.
const FFT: usize = 2048;
/// The widest piece, Hz: more would not go through half the rate.
const PIECE_MAX_HZ: f64 = 2960.0;
/// The Hann window of the finer spectrum, samples (256 ms).
pub const WINDOW: usize = 2048;
/// The blocks of the window that are used. The last eighth of the window would need sound from after the next row, and the newest column of the
/// picture would have to wait for it or change later; without it a column is final when it is drawn.
const WINDOW_BLOCKS: usize = 7;
const USED: usize = WINDOW_BLOCKS * BLOCK;
/// The end of the used part fades out over so many samples, so that a loud station has no skirt.
const FADE: usize = 256;
/// Half the length of the filter for each time the sound is thinned.
const HALF: usize = 7;
/// Below this no level goes, linear.
const POWER_FLOOR: f32 = 1e-12;

/// A piece of the band whose finer spectrum is made: a view and a quarter of it more on each side, so that small moves need nothing new. Its columns
/// stand on a grid that does not depend on the piece, so that the picture does not shimmer when the piece changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    /// The sound is thinned so many times: 2, 4 or 8. The columns are `8000 / 2048 / thin` Hz wide.
    pub thin: u32,
    /// The first column, counted from 0 Hz.
    pub first: u32,
    /// The number of columns.
    pub cols: u32,
}

impl Piece {
    /// The piece for a view.
    pub fn of(view: View) -> Piece {
        let w = view.width().min(FINE_MAX_HZ);
        let more = (w / 4.0).min((PIECE_MAX_HZ - w) / 2.0);
        let lo = (view.lo - more).max(BAND_HZ.0);
        let hi = (view.lo + w + more).min(BAND_HZ.1);
        let thin = match hi - lo {
            w if w <= PIECE_MAX_HZ / 4.0 => 8,
            w if w <= PIECE_MAX_HZ / 2.0 => 4,
            _ => 2,
        };
        let step = 8000.0 / FFT as f64 / f64::from(thin);
        let first = (lo / step).floor();
        Piece {
            thin,
            first: first as u32,
            cols: ((hi / step).ceil() - first) as u32 + 1,
        }
    }

    /// The width of a column, Hz.
    pub fn step_hz(self) -> f64 {
        8000.0 / FFT as f64 / f64::from(self.thin)
    }

    /// The edges of the picture of the piece, Hz: a column is drawn half its width to both sides of its frequency.
    pub fn edges_hz(self) -> (f64, f64) {
        let step = self.step_hz();
        let lo = (f64::from(self.first) - 0.5) * step;
        (lo, lo + f64::from(self.cols) * step)
    }

    /// Whether the picture of this piece can show the view as finely as one made for it.
    pub fn serves(self, view: View) -> bool {
        let (lo, hi) = self.edges_hz();
        lo <= view.lo && hi >= view.hi && self.thin >= Piece::of(view).thin
    }

    /// Whether the numbers can be those of [`Piece::of`]; asked before memory is taken for a message.
    pub fn valid(self) -> bool {
        let (lo, hi) = self.edges_hz();
        matches!(self.thin, 2 | 4 | 8)
            && (2..=FFT as u32).contains(&self.cols)
            && hi - lo <= PIECE_MAX_HZ * 2.0 / f64::from(self.thin) + 4.0 * self.step_hz()
            && lo > 0.0
            && hi < 4000.0
    }
}

/// The spectrum of one piece: the windowed sound is mixed down, filtered and thinned, and transformed with zeros behind it.
struct Maker {
    piece: Piece,
    /// The taps of the filter, turned to the middle of the piece.
    re: Vec<f32>,
    im: Vec<f32>,
    /// Turns the thinned samples down to 0 Hz.
    mix: Vec<C32>,
    fft: Arc<dyn Fft<f32>>,
    buf: Vec<C32>,
    scratch: Vec<C32>,
    scale: f32,
    /// The windowed sound with silence round it.
    x: Vec<f32>,
}

/// The modified Bessel function of order 0, for the Kaiser window.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..30 {
        term *= (x / (2.0 * f64::from(k))).powi(2);
        sum += term;
    }
    sum
}

/// The dot product of sound with complex taps, eight at a time so that the compiler can use the vector unit.
fn dot(x: &[f32], re: &[f32], im: &[f32]) -> C32 {
    let (mut a, mut b) = ([0f32; 8], [0f32; 8]);
    let (x, re, im) = (
        x.as_chunks::<8>().0,
        re.as_chunks::<8>().0,
        im.as_chunks::<8>().0,
    );
    for ((x, r), i) in x.iter().zip(re).zip(im) {
        for k in 0..8 {
            a[k] += x[k] * r[k];
            b[k] += x[k] * i[k];
        }
    }
    C32::new(a.iter().sum(), b.iter().sum())
}

impl Maker {
    fn new(piece: Piece) -> Maker {
        let d = piece.thin as usize;
        let half = HALF * d;
        // a windowed sinc, Kaiser, 60 dB
        let h: Vec<f64> = (0..=2 * half)
            .map(|i| {
                let k = i as f64 - half as f64;
                let x = PI * k / d as f64;
                let sinc = if k == 0.0 { 1.0 } else { x.sin() / x };
                let edge = k / half as f64;
                sinc * bessel_i0(5.65 * (1.0 - edge * edge).max(0.0).sqrt())
            })
            .collect();
        let gain: f64 = h.iter().sum();
        let mid = f64::from(piece.first + piece.cols / 2) * piece.step_hz();
        let omega = 2.0 * PI * mid / 8000.0;
        let taps = h.len().next_multiple_of(8);
        let tap = |f: fn(f64) -> f64, sign: f64| -> Vec<f32> {
            (0..taps)
                .map(|i| {
                    let v = h.get(i).copied().unwrap_or(0.0);
                    (sign * v / gain * f(omega * (i as f64 - half as f64))) as f32
                })
                .collect()
        };
        let fft = FftPlanner::new().plan_fft_forward(FFT);
        let sum = WINDOW as f32 / 2.0 / d as f32;
        Maker {
            piece,
            re: tap(f64::cos, 1.0),
            im: tap(f64::sin, -1.0),
            mix: (0..USED / d)
                .map(|j| {
                    let a = omega * (j * d) as f64;
                    C32::new(a.cos() as f32, -a.sin() as f32)
                })
                .collect(),
            buf: vec![C32::default(); FFT],
            scratch: vec![C32::default(); fft.get_inplace_scratch_len()],
            fft,
            scale: 4.0 / (sum * sum),
            x: vec![0.0; half + USED + taps],
        }
    }

    /// Puts the levels of the row `no` (linear) into `out` where they are above what is there.
    fn row(&mut self, sound: &Sound, window: &[f32], no: u64, out: &mut [f32]) {
        let d = self.piece.thin as usize;
        let half = HALF * d;
        let take = sound.take_of(no);
        for (b, x) in self.x[half..half + USED]
            .as_chunks_mut::<BLOCK>()
            .0
            .iter_mut()
            .enumerate()
        {
            // the middle of the row lies between the second and the third block before its end, the middle of the window after its fourth block
            match (no + b as u64)
                .checked_sub(5)
                .and_then(|n| sound.block(n, take))
            {
                Some((q, scale)) => {
                    for ((x, q), w) in x.iter_mut().zip(q).zip(&window[b * BLOCK..]) {
                        *x = f32::from(*q) * scale * w;
                    }
                }
                None => x.fill(0.0),
            }
        }
        self.buf.fill(C32::default());
        for (j, (b, m)) in self.buf.iter_mut().zip(&self.mix).enumerate() {
            *b = dot(&self.x[j * d..j * d + self.re.len()], &self.re, &self.im) * m;
        }
        self.fft
            .process_with_scratch(&mut self.buf, &mut self.scratch);
        let cols = self.piece.cols as usize;
        for (c, o) in out.iter_mut().take(cols).enumerate() {
            let p = self.buf[(c + FFT - cols / 2) % FFT].norm_sqr() * self.scale;
            if p > *o {
                *o = p;
            }
        }
    }
}

/// The finer picture of the piece that is seen: takes the sound all the time and makes columns only while somebody is zoomed in. Nothing is allocated for
/// a row or a column.
#[derive(Default)]
pub struct Zoomer {
    /// The kept sound.
    pub sound: Sound,
    window: Vec<f32>,
    maker: Option<Maker>,
    plain: Option<Box<Plain>>,
}

/// What [`Zoomer::plain`] works in; taken at its first call.
struct Plain {
    analyzer: SpectrumAnalyzer,
    samples: [f32; SPEC_FFT],
    loudest: [f32; COLS],
}

impl Zoomer {
    /// Chooses the piece whose columns are made; `None` when nobody is zoomed in, or for numbers no piece has.
    pub fn set(&mut self, piece: Option<Piece>) {
        let piece = piece.filter(|p| p.valid());
        if self.piece() == piece {
            return;
        }
        if self.window.is_empty() {
            self.window = (0..USED)
                .map(|n| {
                    let hann = 0.5 - 0.5 * (2.0 * PI * n as f64 / WINDOW as f64).cos();
                    let k = (n + FADE).saturating_sub(USED) as f64;
                    let fade = 0.5 + 0.5 * (PI * k / FADE as f64).cos();
                    (hann * fade) as f32
                })
                .collect();
            let gain = WINDOW as f32 / 2.0 / self.window.iter().sum::<f32>();
            self.window.iter_mut().for_each(|w| *w *= gain);
        }
        self.maker = piece.map(Maker::new);
    }

    /// The piece whose columns are made.
    pub fn piece(&self) -> Option<Piece> {
        self.maker.as_ref().map(|m| m.piece)
    }

    /// A column of the picture of the past as it was drawn live (FUNC8.5): the bins of today's spectrum (26..=511) in dB, for every bin the loudest
    /// of the `rows` rows that end with the row `no`. The sound is taken as the engine heard it, also over a turned dial; a row that would reach
    /// from one engine into another is left out. False, and `out` is left alone, when a block is not kept any more, `rows` is 0 or more than
    /// [`PLAIN_ROWS_MAX`], no row is left, or `out` is shorter than the column.
    pub fn plain(&mut self, no: u64, rows: u32, out: &mut [f32]) -> bool {
        if out.len() < COLS || !self.sound.has_rows(no, rows) {
            return false;
        }
        let p = self.plain.get_or_insert_with(|| {
            Box::new(Plain {
                analyzer: SpectrumAnalyzer::new(),
                samples: [0.0; SPEC_FFT],
                loudest: [0.0; COLS],
            })
        });
        p.loudest.fill(0.0);
        let mut made = false;
        for r in 0..u64::from(rows) {
            if !self.sound.window(no - r, &mut p.samples) {
                continue;
            }
            made = true;
            let power = p.analyzer.window_power(&p.samples);
            for (a, &v) in p.loudest.iter_mut().zip(&power[FIRST_BIN..=LAST_BIN]) {
                if v > *a {
                    *a = v;
                }
            }
        }
        if made {
            for (o, &v) in out.iter_mut().zip(&p.loudest) {
                *o = 10.0 * (v + 1e-12).log10();
            }
        }
        made
    }

    /// Gives back what [`Zoomer::plain`] took to work in.
    pub fn forget_plain(&mut self) {
        self.plain = None;
    }

    /// Makes a column of the picture into `out` (one level for each column of the piece, dB): the loudest of the `rows` rows that end with the row `no`.
    /// False, and `out` is left alone, when there is no piece, `out` is too short or the sound is no longer kept. A row needs the sound of the next one,
    /// so the newest row of the stream is not asked for before that has come.
    pub fn column(&mut self, no: u64, rows: u32, out: &mut [f32]) -> bool {
        let Some(m) = &mut self.maker else {
            return false;
        };
        let cols = m.piece.cols as usize;
        if out.len() < cols || rows == 0 || !self.sound.has(no) {
            return false;
        }
        let out = &mut out[..cols];
        out.fill(POWER_FLOOR);
        for r in 0..u64::from(rows).min(no) {
            m.row(&self.sound, &self.window, no - r, out);
        }
        for v in out {
            *v = 10.0 * v.log10();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::waterfall::{axis_ticks, click_freq_in_range, resolve_click};
    use crate::{Engine, EngineConfig, EngineEvent};
    use cw_core::rng::Rng;
    use serde_json::{json, Value};

    /// Sound of tones (Hz, amplitude) with faint noise.
    fn sound(tones: &[(f64, f64)], n: usize) -> Vec<f32> {
        let mut rng = Rng::from_seed(8);
        (0..n)
            .map(|i| {
                let t = i as f64 / 8000.0;
                let s: f64 = tones
                    .iter()
                    .map(|(f, a)| a * (2.0 * PI * f * t).sin())
                    .sum();
                (s + 1e-4 * rng.normal()) as f32
            })
            .collect()
    }

    /// The sound as the rows of the spectrum bring it.
    fn feed(z: &mut Zoomer, x: &[f32]) {
        z.sound.push(&x[..1024]);
        for b in x[1024..].as_chunks::<BLOCK>().0 {
            z.sound.push(b);
        }
    }

    fn column(z: &mut Zoomer, no: u64, rows: u32) -> Vec<f32> {
        let mut out = vec![0.0; z.piece().unwrap().cols as usize];
        assert!(z.column(no, rows, &mut out));
        out
    }

    /// The level at a frequency, dB: the nearest column.
    fn level(p: Piece, col: &[f32], hz: f64) -> f32 {
        col[(hz / p.step_hz()).round() as usize - p.first as usize]
    }

    #[test]
    fn a_view_stays_in_the_band_and_is_never_too_narrow() {
        let v = View::new(100.0, 400.0);
        assert_eq!((v.lo, v.width()), (BAND_HZ.0, 300.0));
        let v = View::new(3900.0, 4100.0);
        assert_eq!((v.hi, v.width()), (BAND_HZ.1, 200.0));
        assert_eq!(
            View::new(690.0, 710.0),
            View {
                lo: 650.0,
                hi: 750.0
            }
        );
        assert_eq!(View::new(0.0, 9000.0).name(), Some("full"));
        assert_eq!(View::new(f64::NAN, 1.0).name(), Some("full"));
        assert_eq!(
            View::around(700.0, HERE_HZ),
            View {
                lo: 600.0,
                hi: 800.0
            }
        );
        let v = View::around(210.0, HERE_HZ);
        assert_eq!((v.lo, v.width()), (BAND_HZ.0, HERE_HZ));
    }

    /// FUNC8.4: the same arithmetic with the limits of a stream of an SDR: Z4.
    #[test]
    fn other_limits_hold_a_view_as_those_of_the_sound_do() {
        let l = Limits {
            lo: -184_323.0,
            hi: 184_317.0,
            least: 1000.0,
        };
        assert_eq!(l.view(-1e9, 1e9), l.whole());
        assert_eq!(l.view(f64::NAN, 0.0), l.whole());
        assert_eq!(l.view(-10.0, 10.0), l.around(0.0, 5.0));
        assert_eq!(l.around(0.0, 5.0).width(), 1000.0);
        let mut rng = Rng::from_seed(84);
        for _ in 0..2000 {
            let v = l.around(
                l.lo + rng.f64() * (l.hi - l.lo),
                1000.0 * 368f64.powf(rng.f64()),
            );
            assert!(v.lo >= l.lo && v.hi <= l.hi && v.width() > 999.999);
            let moved = l.pan(v, 1e5 * (rng.f64() - 0.5));
            assert!((moved.width() - v.width()).abs() < 1e-6);
            let hz = v.lo + rng.f64() * v.width();
            let z = l.zoom(v, hz, 0.4 + 2.0 * rng.f64());
            assert!(z.lo >= l.lo && z.hi <= l.hi && z.width() > 999.999);
            if z.lo > l.lo && z.hi < l.hi {
                let place = |v: View| (hz - v.lo) / v.width() * 3840.0;
                assert!((place(v) - place(z)).abs() < 1e-3);
            }
            let to = l.lo + rng.f64() * (l.hi - l.lo);
            let f = l.follow(v, to);
            assert!((f.lo..=f.hi).contains(&to) && (f.width() - v.width()).abs() < 1e-6);
            assert_eq!(l.follow(f, f.lo + 0.5 * f.width()), f);
        }
        // a picture narrower than the narrowest view is seen whole
        let small = Limits {
            hi: l.lo + 500.0,
            ..l
        };
        assert_eq!(small.around(0.0, 1.0), small.whole());
    }

    #[test]
    fn the_three_spans_give_the_numbers_they_always_gave() {
        for n in SPAN_NAMES {
            let v = View::span(n);
            assert_eq!(v.name(), Some(n));
            assert_eq!(v.fracs(), span_fracs(n));
            assert!(!v.fine());
            assert_eq!(v.ticks(1280.0, 58.0), axis_ticks_in(n));
            for i in 0..=1000u16 {
                let f = f32::from(i) / 1000.0;
                assert_eq!(v.image_frac(f), crate::waterfall::span_to_image_frac(n, f));
            }
        }
        assert_eq!(View::span("else").ticks(600.0, 58.0), axis_ticks());
    }

    #[test]
    fn zooming_keeps_the_frequency_under_the_pointer() {
        // P6: at most one pixel of a picture 1920 pixels wide, as long as no edge of the band is met
        let mut v = View::span("cw");
        for k in 0..60 {
            let place = 0.3 + 0.01 * f64::from(k % 40);
            let hz = v.lo + place * v.width();
            let before = f64::from(v.frac_of(hz));
            v = v.zoom(hz, if k % 5 == 4 { ZOOM_STEP } else { 0.9 });
            assert!((f64::from(v.frac_of(hz)) - before).abs() * 1920.0 < 1.0);
        }
        // at the edge of the band the view stops, and keeps the width that was asked for
        let v = View::new(BAND_HZ.0, 499.0).zoom(490.0, ZOOM_STEP);
        assert_eq!(v.lo, BAND_HZ.0);
        assert!((v.width() - 1.5 * (499.0 - BAND_HZ.0)).abs() < 1e-9);
        assert_eq!(v.pan(-50.0), v);
        assert_eq!(v.pan(9e9).hi, BAND_HZ.1);
        assert!((v.pan(9e9).width() - v.width()).abs() < 1e-9);
    }

    #[test]
    fn the_view_goes_with_a_tone_that_drifts_into_its_last_tenth() {
        let v = View::new(600.0, 800.0);
        assert_eq!(v.drift(700.0, 779.0, None), v);
        assert_eq!(v.drift(779.0, 781.0, None), View::new(601.0, 801.0));
        assert_eq!(v.drift(621.0, 619.0, None), View::new(599.0, 799.0));
        // 0.1 Hz at a time and 2 Hz to and fro: the view only ever goes one way and stops when the tone does
        let (mut view, mut was, mut moves) = (v, 770.0, 0);
        for i in 1..=400 {
            let now = 770.0 + 0.1 * f64::from(i.min(200)) + if i % 2 == 0 { 1.0 } else { -1.0 };
            let next = view.drift(was, now, None);
            assert!(next.lo >= view.lo, "{i}: back from {view:?} to {next:?}");
            assert!(next.hi - now >= 20.0 - 1e-6, "{i}: {now} in {next:?}");
            moves += u32::from(i > 201 && next != view);
            (view, was) = (next, now);
        }
        assert_eq!(moves, 0);
        // where the operator put it, at the edge or outside, it stays until it leaves the picture
        assert_eq!(v.drift(795.0, 796.0, None), v);
        assert_eq!(v.drift(799.0, 801.0, None), v.follow(801.0));
        assert_eq!(v.drift(900.0, 901.0, None), v);
        // the station that the click tuned to is heard: from the middle to the edge, and a little beside it
        assert_eq!(v.drift(700.0, 795.0, Some(795.0)), v);
        assert_eq!(v.drift(700.0, 779.0, Some(782.0)), v);
        assert_eq!(v.drift(782.0, 779.0, Some(782.0)), v);
        assert_eq!(v.drift(799.0, 801.0, Some(795.0)), v.follow(801.0));
    }

    /// The rule of [`Follower`]: a held button, a rest, and what the station and the operator do meanwhile.
    #[test]
    fn a_view_waits_for_the_pointer_before_it_goes_with_a_station() {
        let v = View::new(600.0, 800.0);
        let at = |f: &mut Follower, t: f64, view: View, hz: f64| {
            f.go(AUDIO, view, t, Some((1, hz)), None)
        };
        let new = |hz: f64| {
            let mut f = Follower::default();
            f.see(false, 0.0, Some((1, hz)));
            f
        };
        // held: nothing moves, however long; at the release the view catches up, also with a station that has left it
        for (end, want) in [(790.0, v.follow(790.0)), (850.0, v.follow(850.0))] {
            let mut f = new(770.0);
            f.pointer(1.0, true, true);
            assert_eq!(at(&mut f, 1.5, v, 785.0), v);
            assert_eq!(at(&mut f, 30.0, v, end), v);
            f.pointer(30.0, false, false);
            assert_eq!(at(&mut f, 30.0, v, end), want);
            assert_eq!(at(&mut f, 40.0, want, end), want);
        }
        // the rest: into the last tenth after a second, out of the picture at once
        let mut f = new(770.0);
        f.pointer(1.0, false, true);
        assert_eq!(at(&mut f, 1.1, v, 785.0), v);
        assert_eq!(at(&mut f, 1.99, v, 790.0), v);
        assert_eq!(at(&mut f, 2.0, v, 790.0), v.follow(790.0));
        let mut f = new(770.0);
        f.pointer(1.0, false, true);
        assert_eq!(at(&mut f, 1.1, v, 801.0), v.follow(801.0));
        // moved away during the hold: it stays away
        let mut f = new(770.0);
        f.pointer(1.0, true, true);
        let away = View::new(1000.0, 1200.0);
        assert_eq!(at(&mut f, 1.5, away, 790.0), away);
        f.pointer(2.0, false, false);
        for t in [2.0, 2.5, 5.0, 6.0] {
            assert_eq!(at(&mut f, t, away, 790.0 + t), away);
        }
        // another station after the wait, or none between
        for heard in [Some((2, 850.0)), None] {
            let mut f = new(770.0);
            f.pointer(1.0, true, true);
            f.pointer(1.0, false, false);
            assert_eq!(f.go(AUDIO, v, 5.0, heard, None), v);
            assert_eq!(f.go(AUDIO, v, 5.1, Some((2, 850.0)), None), v);
        }
        // a step of the tuning during the hold keeps the place; a picture that is gone holds nothing
        let mut f = new(770.0);
        f.pointer(1.0, true, true);
        f.see(true, 2.0, Some((1, 795.0)));
        f.let_go();
        assert_eq!(at(&mut f, 3.0, v, 795.0), v.follow(795.0));
    }

    /// Random histories of the pointer and of a station with the view after each step, for the page: `[t, held, moved, view or null, channel or null, Hz,
    /// clicked or null, view after it]`.
    fn follower_vectors() -> Vec<Value> {
        let mut rng = Rng::from_seed(841);
        (0..12)
            .map(|_| {
                let (mut f, mut view, mut hz) =
                    (Follower::default(), View::new(600.0, 800.0), 700.0);
                let (mut t, mut held, mut channel) = (0.0, false, 1);
                let steps: Vec<Value> = (0..80)
                    .map(|_| {
                        t += rng.range(0.05, 0.6);
                        hz += rng.range(-3.0, 9.0);
                        if rng.range(0.0, 1.0) < 0.15 {
                            held = !held;
                        }
                        let moved = rng.range(0.0, 1.0) < 0.2;
                        let set = (rng.range(0.0, 1.0) < 0.06)
                            .then(|| View::around(hz + rng.range(-160.0, 160.0), 200.0));
                        if rng.range(0.0, 1.0) < 0.03 {
                            channel += 1;
                        }
                        let heard = (rng.range(0.0, 1.0) > 0.02).then_some((channel, hz));
                        let clicked = (rng.range(0.0, 1.0) < 0.1).then_some(hz);
                        view = set.unwrap_or(view);
                        f.pointer(t, held, moved);
                        view = f.go(AUDIO, view, t, heard, clicked);
                        json!([
                            t,
                            held,
                            moved,
                            set.map(|v| [v.lo, v.hi]),
                            heard.map(|h| h.0),
                            hz,
                            clicked,
                            [view.lo, view.hi]
                        ])
                    })
                    .collect();
                json!(steps)
            })
            .collect()
    }

    #[test]
    fn the_view_follows_the_tone_by_no_more_than_it_must() {
        let v = View::new(600.0, 800.0);
        assert_eq!(v.follow(700.0), v);
        assert_eq!(v.follow(621.0), v);
        assert_eq!(
            v.follow(610.0),
            View {
                lo: 590.0,
                hi: 790.0
            }
        );
        assert_eq!(
            v.follow(1000.0),
            View {
                lo: 820.0,
                hi: 1020.0
            }
        );
        assert_eq!(v.follow(200.0).lo, BAND_HZ.0);
    }

    #[test]
    fn rtty_keeps_both_tones_in_sight() {
        let v = View::new(600.0, 800.0);
        assert_eq!(v.holding(None), v);
        let tones = Some((2295.0, 2125.0));
        let h = v.holding(tones);
        assert!(h.lo <= 2095.0 && h.hi >= 2325.0 && (h.width() - 230.0).abs() < 1e-9);
        let wide = View::new(2000.0, 2400.0);
        assert_eq!(wide.holding(tones), wide);
        assert_eq!(wide.pan(200.0).holding(tones).lo, 2095.0);
        assert_eq!(View::span("cw").holding(tones).name(), Some("full"));
    }

    #[test]
    fn the_finer_piece_is_a_quarter_more_on_each_side() {
        for (view, thin) in [
            (View::new(600.0, 800.0), 8),
            (View::new(500.0, 1400.0), 4),
            (View::new(1000.0, 3000.0), 2),
            (View::new(BAND_HZ.0, 300.0), 8),
            (View::new(3896.0, BAND_HZ.1), 8),
        ] {
            assert!(view.fine());
            let p = Piece::of(view);
            assert!(p.valid() && p.serves(view), "{p:?}");
            assert_eq!(p.thin, thin);
            assert!(p.cols <= 1520, "{p:?}");
            let (lo, hi) = p.edges_hz();
            let more = (view.width() / 4.0).min(480.0) - 2.0 * p.step_hz();
            assert!(lo <= BAND_HZ.0 || lo <= view.lo - more);
            assert!(hi >= BAND_HZ.1 || hi >= view.hi + more);
        }
        let p = Piece::of(View::new(600.0, 800.0));
        assert!(p.serves(View::new(560.0, 760.0)) && !p.serves(View::new(540.0, 740.0)));
        assert!(!Piece::of(View::new(500.0, 1400.0)).serves(View::new(600.0, 800.0)));
        assert!(!View::new(500.0, 2600.0).fine());
        for bad in [
            (3, 1300, 600),
            (8, 0, 600),
            (8, 1300, 4000),
            (2, 1900, 1520),
        ] {
            let (thin, first, cols) = bad;
            assert!(!Piece { thin, first, cols }.valid(), "{bad:?}");
        }
    }

    #[test]
    fn the_finer_row_has_the_level_and_the_time_of_todays() {
        let mut x = sound(&[(700.0, 0.1), (740.0, 0.001)], 24_000);
        // a tone that begins at sample 12000
        for (i, v) in x.iter_mut().enumerate().skip(12_000) {
            *v += (0.1 * (2.0 * PI * 620.0 * i as f64 / 8000.0).sin()) as f32;
        }
        let mut z = Zoomer::default();
        z.set(Some(Piece::of(View::new(600.0, 800.0))));
        feed(&mut z, &x);
        let col = column(&mut z, 40, 1);
        assert!((level(z.piece().unwrap(), &col, 700.0) + 20.0).abs() < 0.2);
        // 40 dB down and 40 Hz away the faint one is still seen as it is
        assert!((level(z.piece().unwrap(), &col, 740.0) + 60.0).abs() < 2.0);
        assert!(level(z.piece().unwrap(), &col, 770.0) < -70.0);
        // the row whose middle is nearest to the beginning has half the amplitude, as today's row has: the row `no` has its middle at 256 no - 512
        let p = z.piece().unwrap();
        let half = (4..80)
            .find(|no| level(p, &column(&mut z, *no, 1), 620.0) > -26.2)
            .unwrap();
        assert!(
            (256.0 * half as f64 - 512.0 - 12_000.0).abs() <= 256.0,
            "{half}"
        );
        // a column is the loudest of its rows
        let all: Vec<Vec<f32>> = (50..55).map(|no| column(&mut z, no, 1)).collect();
        for (c, v) in column(&mut z, 54, 5).into_iter().enumerate() {
            let m = all.iter().map(|r| r[c]).fold(f32::MIN, f32::max);
            assert!((v - m).abs() < 1e-4);
        }
    }

    #[test]
    fn a_piece_shows_what_a_long_transform_shows() {
        // in pieces of every width, at the edges of the band too: a tone has its level in its place and nothing is mirrored into the piece
        for (view, tones) in [
            (View::new(BAND_HZ.0, 299.0), [205.0, 290.0]),
            (View::new(500.0, 1400.0), [510.0, 1390.0]),
            (View::new(1000.0, 3000.0), [1010.0, 2990.0]),
            (View::new(3890.0, BAND_HZ.1), [3900.0, 3990.0]),
        ] {
            let mut z = Zoomer::default();
            z.set(Some(Piece::of(view)));
            feed(&mut z, &sound(&[(tones[0], 0.1), (tones[1], 0.1)], 8192));
            let col = column(&mut z, 20, 1);
            let p = z.piece().unwrap();
            for t in tones {
                assert!(
                    (level(z.piece().unwrap(), &col, t) + 20.0).abs() < 1.5,
                    "{view:?} {t}"
                );
            }
            for (c, v) in col.iter().enumerate() {
                let hz = f64::from(p.first + c as u32) * p.step_hz();
                if tones.iter().all(|t| (t - hz).abs() > 40.0) {
                    assert!(*v < -70.0, "{view:?}: {v} dB at {hz} Hz");
                }
            }
        }
    }

    #[test]
    fn a_column_made_live_is_the_one_made_again() {
        // the newest column is made when the next row has come; the sound that comes later changes nothing in it, so the picture never flickers
        let x = sound(&[(700.0, 0.1)], 40_000);
        let mut z = Zoomer::default();
        z.set(Some(Piece::of(View::new(600.0, 800.0))));
        let mut live = Vec::new();
        z.sound.push(&x[..1024]);
        for b in x[1024..].as_chunks::<BLOCK>().0 {
            let no = z.sound.push(b) - 1;
            live.push((no, column(&mut z, no, 1)));
        }
        for (no, was) in live {
            assert_eq!(was, column(&mut z, no, 1), "row {no}");
        }
    }

    #[test]
    fn the_sound_of_the_longest_picture_fits_in_5_mb_and_is_taken_once() {
        let mut s = Sound::default();
        assert_eq!(s.bytes(), 0);
        s.push(&[0.5; 1024]);
        let bytes = s.bytes();
        // P10
        assert!(bytes <= 5_000_000, "{bytes}");
        for _ in 0..SOUND_BLOCKS + 100 {
            s.push(&[0.5; BLOCK]);
        }
        assert_eq!(s.bytes(), bytes);
        let newest = s.newest();
        assert_eq!(newest, 4 + SOUND_BLOCKS as u64 + 100);
        // 256 columns, one a second
        assert!(s.has(newest) && s.has(newest - 8000) && !s.has(newest - 8190));
        assert!(!s.has(0) && !s.has(newest + 1));
    }

    #[test]
    fn faint_and_loud_sound_are_both_kept() {
        for a in [1e-4, 3.9] {
            let mut z = Zoomer::default();
            z.set(Some(Piece::of(View::new(600.0, 800.0))));
            let x: Vec<f32> = (0..8192)
                .map(|i| (a * (2.0 * PI * 700.0 * f64::from(i) / 8000.0).sin()) as f32)
                .collect();
            feed(&mut z, &x);
            let col = column(&mut z, 20, 1);
            assert!(
                (f64::from(level(z.piece().unwrap(), &col, 700.0)) - 20.0 * a.log10()).abs() < 0.2
            );
        }
    }

    #[test]
    fn a_new_stream_does_not_reach_into_the_old_one() {
        let mut z = Zoomer::default();
        z.set(Some(Piece::of(View::new(600.0, 800.0))));
        let (a, b) = (sound(&[(700.0, 0.1)], 8192), sound(&[(640.0, 0.1)], 8192));
        feed(&mut z, &a);
        let last = z.sound.newest();
        feed(&mut z, &b);
        // a stream that begins or ends sharply has a skirt of its own, 38 dB down at 60 Hz: anything of the other one would be 17 dB higher
        // the rows of the old stream stay where they were heard; the first of the new one knows nothing of it
        let col = column(&mut z, last, 1);
        assert!(
            level(z.piece().unwrap(), &col, 700.0) > -22.0
                && level(z.piece().unwrap(), &col, 640.0) < -55.0
        );
        let col = column(&mut z, last + 4, 1);
        assert!(
            level(z.piece().unwrap(), &col, 640.0) > -22.0
                && level(z.piece().unwrap(), &col, 700.0) < -55.0
        );
        // the band moves in the middle of a stream: the newest four blocks are the first of the new one
        let mut z = Zoomer::default();
        z.set(Some(Piece::of(View::new(600.0, 800.0))));
        feed(&mut z, &a);
        for x in b[..1024].chunks(BLOCK) {
            z.sound.push(x);
        }
        z.sound.cut();
        for x in b[1024..].chunks(BLOCK) {
            z.sound.push(x);
        }
        let col = column(&mut z, last + 4, 1);
        assert!(
            level(z.piece().unwrap(), &col, 640.0) > -22.0
                && level(z.piece().unwrap(), &col, 700.0) < -55.0
        );
    }

    #[test]
    fn nothing_is_made_without_a_piece_or_without_sound() {
        let mut z = Zoomer::default();
        let mut out = vec![7.0; 2000];
        assert!(!z.column(1, 1, &mut out));
        let piece = Piece::of(View::new(600.0, 800.0));
        z.set(Some(piece));
        assert_eq!(z.piece(), Some(piece));
        assert!(!z.column(1, 1, &mut out), "no sound yet");
        feed(&mut z, &sound(&[], 4096));
        assert!(!z.column(8, 1, &mut out[..10]) && !z.column(99, 1, &mut out));
        assert!(!z.column(8, 0, &mut out));
        assert!(z.column(8, 3, &mut out) && out[1999] == 7.0);
        z.set(Some(Piece {
            thin: 5,
            first: 9,
            cols: 9,
        }));
        assert_eq!(z.piece(), None);
        z.set(None);
        assert!(!z.column(8, 1, &mut out));
    }

    /// PARIS sent again and again with edges of 5 ms, as `docs/results/func8/windows.py` keys it.
    fn keying(wpm: f64, seconds: f64, start: f64) -> Vec<f64> {
        let mut env = vec![0.0f64; (seconds * 8000.0) as usize];
        let (dot, mut t) = (1.2 / wpm, start);
        while t < seconds {
            for letter in [".--.", ".-", ".-.", "..", "..."] {
                for e in letter.chars() {
                    let d = dot * if e == '-' { 3.0 } else { 1.0 };
                    let (i, j) = ((t * 8000.0) as usize, ((t + d + 0.005) * 8000.0) as usize);
                    for (n, v) in env.iter_mut().enumerate().take(j + 1).skip(i) {
                        let s = n as f64 / 8000.0;
                        let edge = ((s - t) / 0.005)
                            .min((t + d + 0.005 - s) / 0.005)
                            .clamp(0.0, 1.0);
                        *v = 0.5 - 0.5 * (PI * edge).cos();
                    }
                    t += d + dot;
                }
                t += 2.0 * dot;
            }
            t += 4.0 * dot;
        }
        env
    }

    #[test]
    fn two_stations_close_to_each_other_are_two_traces() {
        // P7: two equally loud stations; in the rows where both have the key down the valley between them is at least 6 dB deep
        for wpm in [18.0, 28.0, 40.0] {
            for (gap, share) in [(40.0, 0.95), (30.0, 0.85)] {
                let (a, b) = (keying(wpm, 40.0, 0.0), keying(wpm * 0.93, 40.0, 0.41));
                let mut rng = Rng::from_seed(1);
                let x: Vec<f32> = (0..a.len())
                    .map(|n| {
                        let w = 2.0 * PI * n as f64 / 8000.0;
                        let s = a[n] * (w * 660.0).sin() + b[n] * (w * (660.0 + gap) + 1.0).sin();
                        (0.05 * s + 0.002 * rng.normal()) as f32
                    })
                    .collect();
                let mut z = Zoomer::default();
                z.set(Some(Piece::of(View::new(600.0, 800.0))));
                feed(&mut z, &x);
                let (mut rows, mut seen) = (0, 0);
                for no in 6..z.sound.newest() {
                    let middle = (no as usize * BLOCK) - 512;
                    if a[middle] <= 0.9 || b[middle] <= 0.9 {
                        continue;
                    }
                    let col = column(&mut z, no, 1);
                    let p = z.piece().unwrap();
                    let at = |hz: f64| (hz / p.step_hz()).round() as usize - p.first as usize;
                    let max = |r: &[f32]| r.iter().copied().fold(f32::MIN, f32::max);
                    let left = max(&col[at(650.0)..=at(665.0)]);
                    let right = max(&col[at(655.0 + gap)..=at(670.0 + gap)]);
                    let low = col[at(660.0)..=at(660.0 + gap)]
                        .iter()
                        .copied()
                        .fold(f32::MAX, f32::min);
                    rows += 1;
                    seen += u32::from(left.min(right) - low >= 6.0);
                }
                let got = f64::from(seen) / f64::from(rows);
                println!("P7: {wpm} WPM, {gap} Hz apart: {seen} of {rows} rows ({got:.3})");
                assert!(rows > 200 && got >= share, "{wpm} WPM, {gap} Hz: {got}");
            }
        }
    }

    #[test]
    fn the_engine_gives_the_sound_of_each_row() {
        let x = sound(&[(700.0, 0.1)], 20_000);
        let cfg = EngineConfig {
            rtty: None,
            sample_rate: 8000,
            mode: crate::Mode::Fixed { freq_hz: 600.0 },
            decoder: crate::DecoderKind::Classic,
            afc: true,
            emit_spectrum: true,
            capture_features: false,
            context: None,
        };
        let mut e = Engine::new(cfg).unwrap();
        let mut ev = Vec::new();
        for b in x.chunks(777) {
            e.push_audio(b, &mut ev);
        }
        e.finish(&mut ev);
        let mut all = Vec::new();
        for (k, s) in ev
            .iter()
            .filter_map(|e| match e {
                EngineEvent::Spectrum { sound, .. } => Some(sound),
                _ => None,
            })
            .enumerate()
        {
            assert_eq!(s.len(), if k == 0 { 1024 } else { 256 });
            all.extend_from_slice(s);
        }
        assert_eq!(all.len(), 20_000 / 256 * 256);
        assert_eq!(all, x[..all.len()]);
    }

    /// The spectrum rows of an engine that hears `x`: for each its power and its sound.
    fn engine_rows(x: &[f32]) -> Vec<(Vec<f32>, Vec<f32>)> {
        let mut e = Engine::new(EngineConfig {
            rtty: None,
            sample_rate: 8000,
            mode: crate::Mode::Fixed { freq_hz: 600.0 },
            decoder: crate::DecoderKind::Classic,
            afc: true,
            emit_spectrum: true,
            capture_features: false,
            context: None,
        })
        .unwrap();
        let mut events = Vec::new();
        e.push_audio(x, &mut events);
        events
            .into_iter()
            .filter_map(|ev| match ev {
                EngineEvent::Spectrum { power, sound, .. } => {
                    Some((power.to_vec(), sound.to_vec()))
                }
                _ => None,
            })
            .collect()
    }

    /// FUNC8.5: a column of the past is the column that was drawn live. Four minutes of simulated traffic in two engines, with noise, silence and a turned
    /// dial (a cut), in columns of 1 to 31 rows.
    #[test]
    fn a_column_of_the_past_is_the_one_that_was_drawn() {
        let mut rng = Rng::from_seed(85);
        let mut traffic = |seconds: usize, quiet: (usize, usize)| -> Vec<f32> {
            (0..seconds * 8000)
                .map(|i| {
                    let t = i as f64 / 8000.0;
                    if (quiet.0 * 8000..quiet.1 * 8000).contains(&i) {
                        return 0.0;
                    }
                    // a loud station and a faint one, both keyed
                    let a = if (t * 1.7).fract() < 0.6 { 0.3 } else { 0.0 };
                    let b = if (t * 2.3).fract() < 0.5 { 0.002 } else { 0.0 };
                    let s = a * (2.0 * PI * 700.0 * t).sin() + b * (2.0 * PI * 1450.0 * t).sin();
                    (s + 1e-3 * rng.normal()) as f32
                })
                .collect()
        };
        let engines = [
            engine_rows(&traffic(150, (60, 90))),
            engine_rows(&traffic(100, (101, 101))),
        ];
        let mut z = Zoomer::default();
        // (number of the row, its live levels, the engine)
        let mut live: Vec<(u64, Vec<f32>, usize)> = Vec::new();
        for (engine, rows) in engines.iter().enumerate() {
            for (k, (power, sound)) in rows.iter().enumerate() {
                let no = z.sound.push(sound);
                if k == 500 {
                    z.sound.cut();
                }
                live.push((no, power[FIRST_BIN..=LAST_BIN].to_vec(), engine));
            }
        }
        assert!(live.len() > 7500);
        let (mut bins, mut off, mut checked) = (0u64, 0u64, 0u32);
        let mut out = vec![0.0; COLS];
        let mut at = live.len();
        let mut rows = 0;
        while at > 64 {
            rows = rows % 31 + 1;
            let part = &live[at - rows..at];
            at -= rows;
            let no = part[part.len() - 1].0;
            // a column over the start of the second engine has numbers that are no rows
            if part[0].2 != part[part.len() - 1].2 {
                continue;
            }
            assert!(z.plain(no, rows as u32, &mut out), "{no}");
            checked += 1;
            for (c, v) in out.iter().enumerate() {
                let loudest = part.iter().fold(0.0f32, |m, r| m.max(r.1[c]));
                let want = 10.0 * (loudest + 1e-12).log10();
                bins += 1;
                off += u64::from((v - want).abs() > 0.05);
                assert!((v - want).abs() < 0.25, "row {no}, bin {c}: {v} {want}");
            }
        }
        // the kept sound has 16 bits: a bin in a deep dip of the noise may differ by a little more (C1: 99.9 % of the points within a step of colour)
        assert!(checked > 400 && off * 1000 <= bins, "{off} of {bins}");
    }

    /// The first row of an engine is made of its own four blocks, no row of the past reaches from one engine into another, and a column over the start
    /// of an engine leaves those rows out.
    #[test]
    fn no_row_reaches_from_one_engine_into_another() {
        let mut z = Zoomer::default();
        feed(&mut z, &sound(&[(700.0, 0.3)], 1024 + 256 * 20));
        let old = z.sound.newest();
        feed(&mut z, &sound(&[(1500.0, 0.3)], 1024 + 256 * 20));
        let mut out = vec![0.0; COLS];
        let bin = |hz: f64| (hz / 7.8125).round() as usize - FIRST_BIN;
        for no in old + 1..old + 4 {
            assert!(!z.plain(no, 1, &mut out), "{no}");
        }
        assert!(z.plain(old + 4, 1, &mut out));
        assert!(out[bin(1500.0)] > -15.0 && out[bin(700.0)] < -60.0);
        // the column over the start has both, each from a row of its own engine
        assert!(z.plain(old + 5, 6, &mut out));
        assert!(out[bin(1500.0)] > -15.0 && out[bin(700.0)] > -15.0);
    }

    #[test]
    fn a_column_of_the_past_needs_its_whole_sound() {
        let mut z = Zoomer::default();
        let mut out = vec![0.0; COLS];
        assert!(!z.plain(4, 1, &mut out), "nothing was heard");
        feed(
            &mut z,
            &sound(&[(700.0, 0.3)], 1024 + 256 * (SOUND_BLOCKS + 100)),
        );
        let newest = z.sound.newest();
        assert!(z.plain(newest, 1, &mut out) && z.plain(newest, PLAIN_ROWS_MAX, &mut out));
        for (no, rows) in [
            (newest + 1, 1),
            (newest, 0),
            (newest, PLAIN_ROWS_MAX + 1),
            (0, 1),
        ] {
            assert!(!z.plain(no, rows, &mut out), "{no} {rows}");
        }
        assert!(!z.plain(newest, 1, &mut out[..COLS - 1]), "a short buffer");
        // the oldest row whose four blocks are kept, and with three rows the newest one
        let oldest = newest - SOUND_BLOCKS as u64 + 4;
        assert!(z.plain(oldest, 1, &mut out) && z.plain(oldest + 2, 3, &mut out));
        assert!(!z.plain(oldest - 1, 1, &mut out) && !z.plain(oldest + 2, 4, &mut out));
        z.forget_plain();
        assert!(z.plain(newest, 1, &mut out), "taken again");
    }

    /// Nothing is narrower than what RTTY needs: the view that holds the pair at that width is the one that was asked for.
    #[test]
    fn the_narrowest_view_holds_the_pair() {
        assert_eq!(View::narrowest(None), MIN_SPAN_HZ);
        assert_eq!(View::narrowest(Some((2295.0, 2125.0))), 230.0);
        assert_eq!(View::narrowest(Some((2125.0, 2148.0))), MIN_SPAN_HZ);
        let tones = Some((2125.0, 2295.0));
        let v = View::around(2210.0, View::narrowest(tones));
        assert_eq!(v.holding(tones), v);
    }

    /// A step towards the middle moves nothing; one towards the edge, or beyond it, does.
    #[test]
    fn a_tone_that_comes_back_from_the_edge_moves_nothing() {
        let v = View::new(600.0, 800.0);
        assert_eq!(v.follow_from(605.0, 610.0), v);
        assert_eq!(v.follow_from(795.0, 785.0), v);
        assert_eq!(v.follow_from(610.0, 605.0), View::new(585.0, 785.0));
        assert_eq!(v.follow_from(785.0, 790.0), View::new(610.0, 810.0));
        assert_eq!(v.follow_from(700.0, 900.0), v.follow(900.0));
        assert_eq!(v.follow_from(300.0, 500.0), v.follow(500.0));
    }

    /// More points never zoom less, and both ways are the same.
    #[test]
    fn the_wheel_never_jumps_back() {
        for p in 0..400 {
            let (a, b) = (wheel_times(f64::from(p)), wheel_times(f64::from(p + 1)));
            assert!(b <= a, "{p}: {a} {b}");
            let (up, down) = (wheel_times(-f64::from(p)), wheel_times(-f64::from(p + 1)));
            assert!(down >= up && (a * up - 1.0).abs() < 1e-9, "{p}");
        }
        assert!((wheel_times(100.0) - 0.8025).abs() < 1e-3);
        assert!((wheel_times(5.0) - 0.9512).abs() < 1e-3);
        assert_eq!((wheel_times(-5000.0), wheel_times(5000.0)), (2.0, 0.5));
    }

    /// The ticks of an axis in kHz: every step has a text of its own at every dial, also at one that lies between two of them.
    #[test]
    fn neighbours_on_an_axis_in_khz_never_read_the_same() {
        for step in [
            5.0, 10.0, 20.0, 25.0, 50.0, 100.0, 200.0, 250.0, 500.0, 1000.0,
        ] {
            let d = khz_decimals(step);
            for dial in [7_029_437.0, 7_030_050.0, 7_030_005.0, 14_030_000.0] {
                let text: Vec<String> = (0..60)
                    .map(|k| khz_fixed(dial + f64::from(k) * step, d))
                    .collect();
                assert!(text.windows(2).all(|t| t[0] != t[1]), "{step} {dial}");
            }
        }
        assert_eq!(khz_fixed(14_030_125.0, khz_decimals(25.0)), "14030.125");
        assert_eq!(khz_fixed(7_029_437.0, khz_decimals(20.0)), "7029.44");
        assert_eq!(khz_fixed(7_029_437.0, khz_decimals(100.0)), "7029.44");
        // the steps under 1 kHz look equal
        let quarter: Vec<String> = (0..4)
            .map(|k| khz_fixed(7_029_300.0 + f64::from(k) * 250.0, khz_decimals(250.0)))
            .collect();
        assert_eq!(quarter, ["7029.30", "7029.55", "7029.80", "7030.05"]);
        assert_eq!(khz_fixed(7_029_437.0, khz_decimals(1000.0)), "7029.4");
        let v = View::new(600.0, 800.0);
        assert_eq!(
            (v.tick_step(1280.0, 58.0), v.tick_step(130.0, 18.0)),
            (10.0, 50.0)
        );
    }

    /// The views, pieces, ticks and clicks both editions must agree on. `tools/web/test-zoom.mjs` checks `web/zoom.js` with the same file; a new one is
    /// written by `CW_WRITE_UI_FIXTURES=1 cargo test -p cw-engine zoom`.
    #[test]
    fn the_vectors_of_the_page_are_the_ones_of_the_program() {
        let pair = |v: View| json!([v.lo, v.hi]);
        let mut rng = Rng::from_seed(36);
        let mut views = vec![
            View::span("full"),
            View::span("wide"),
            View::span("cw"),
            View::new(650.0, 750.0),
            View::new(600.0, 800.0),
            View::new(500.0, 1400.0),
            View::new(BAND_HZ.0, 300.0),
            View::new(1000.0, 3000.0),
            View::new(900.0, 3100.0),
        ];
        while views.len() < 40 {
            let w = 100.0 * 38f64.powf(rng.f64());
            views.push(View::around(200.0 + 3800.0 * rng.f64(), w));
        }
        let cases: Vec<Value> = views
            .iter()
            .map(|&v| {
                let at = v.lo + rng.f64() * v.width();
                let times = 0.3 + 2.0 * rng.f64();
                let by = 800.0 * (rng.f64() - 0.5);
                let tone = 200.0 + 3300.0 * rng.f64();
                let tones = [tone, tone + 170.0];
                let near = v.lo + (0.12 * (at - v.lo) / v.width() - 0.01) * v.width();
                let p = Piece::of(v);
                let next = v.pan(by / 4.0);
                json!({
                    "view": pair(v), "name": v.name(), "fine": v.fine(),
                    "at": at, "times": times, "zoom": pair(v.zoom(at, times)),
                    "by": by, "pan": pair(v.pan(by)),
                    "tone": tone, "follow": pair(v.follow(tone)), "from": at, "follow_from": pair(v.follow_from(at, near)), "drift": pair(v.drift(at, near, None)), "clicked": pair(v.drift(at, near, Some(near))), "near": near, "around": pair(View::around(tone, v.width())),
                    "tones": tones, "narrowest": View::narrowest(Some((tones[0], tones[1]))), "holding": pair(v.holding(Some((tones[0], tones[1])))),
                    "piece": [p.thin, p.first, p.cols], "next": pair(next), "serves": p.serves(next),
                    "ticks": v.ticks(1280.0, 58.0), "ticks_h": v.ticks(200.0, 18.0),
                })
            })
            .collect();
        // P5: a click in four views tunes where a click at that frequency tuned before, with and without stations about
        let tracks = [444.4, 640.2, 681.7, 1203.1, 3199.0];
        let clicks: Vec<Value> = [
            // edges that put no place exactly between two steps of 5 Hz, where the last bit of an `f32` decides
            View::new(621.3, 721.3),
            View::new(601.3, 801.3),
            View::span("cw"),
            View::span("full"),
        ]
        .iter()
        .map(|&v| {
            let hz: Vec<Value> = (0..1000u16)
                .map(|i| {
                    let hz = v.hz_at((f32::from(i) + 0.5) / 1000.0);
                    let to = click_freq_in_range(hz_to_frac(hz))
                        .map(|_| resolve_click(hz, &tracks, 100.0).tune_hz());
                    json!(to)
                })
                .collect();
            json!({"view": pair(v), "tunes": hz})
        })
        .collect();
        let wheel: Vec<Value> = (-400..=400)
            .step_by(8)
            .map(|p| json!([p, wheel_times(f64::from(p))]))
            .collect();
        let khz: Vec<Value> = [
            5.0, 10.0, 20.0, 25.0, 50.0, 100.0, 200.0, 250.0, 500.0, 1000.0,
        ]
        .iter()
        .flat_map(|&step| {
            [7_029_437.0, 14_030_050.0, 144_050_005.0].map(|dial: f64| {
                let d = khz_decimals(step);
                json!([step, dial, d, khz_fixed(dial, d)])
            })
        })
        .collect();
        // FUNC8.5: which columns of the past can still be made, after 9000 rows (the oldest sound is gone)
        let mut sound = Zoomer::default();
        sound.sound.push(&[0.0; FIRST_ROW]);
        let mut newest = 1;
        for _ in 1..9000 {
            newest = sound.sound.push(&[0.0; BLOCK]);
        }
        let oldest = newest - SOUND_BLOCKS as u64;
        let kept: Vec<Value> = [
            newest,
            newest + 1,
            oldest + 300,
            oldest + 70,
            oldest + 40,
            oldest + 5,
            oldest + 3,
            oldest,
            3,
        ]
        .into_iter()
        .flat_map(|no| {
            [0, 1, 3, 32, 64, 65]
                .map(|rows| json!([newest, no, rows, sound.sound.has_rows(no, rows)]))
        })
        .collect();
        let new = json!({
            "back": {"log": SOUND_BLOCKS, "row_blocks": ROW_BLOCKS, "rows_max": PLAIN_ROWS_MAX, "kept": kept},
            "about": "FUNC8 (SPEC 36): the arithmetic of the zoomed waterfall, the same in the program and on the page. Made by crates/cw-engine/src/zoom.rs; read also by tools/web/test-zoom.mjs and crates/cw-app",
            "numbers": {"min": MIN_SPAN_HZ, "fine_max": FINE_MAX_HZ, "step": ZOOM_STEP, "pan": PAN_PART, "here": HERE_HZ, "follow": FOLLOW_PART, "rest_s": REST_S, "band": [BAND_HZ.0, BAND_HZ.1]},
            "wheel": wheel,
            "khz": khz,
            "cases": cases,
            "tracks": tracks,
            "capture_hz": 100.0,
            "clicks": clicks,
            "follower": follower_vectors(),
        });
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/ui/zoom-vectors.json");
        let text = format!("{new}\n");
        if std::env::var_os("CW_WRITE_UI_FIXTURES").is_some() {
            std::fs::write(&path, &text).unwrap();
        }
        let kept = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            kept.replace("\r\n", "\n"),
            text,
            "testdata/ui/zoom-vectors.json is out of date: CW_WRITE_UI_FIXTURES=1 cargo test -p cw-engine zoom"
        );
    }
}
