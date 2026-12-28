//! Is there a clear signal being keyed at another tone than the one the decoder listens at (T67.38a)? The windows say so in the empty place of the
//! text: whoever starts for the first time sees a bright trace and no word of what to do with it. It reads the rows of the picture only and
//! changes no decoding.

use cw_dsp::spectrum::{SPEC_BINS, SPEC_BIN_HZ, SPEC_HOP};
use std::collections::VecDeque;

/// How much of the past is looked at, s: four or five words at 20 WPM, a callsign or two at 8 WPM. It is also the time after which the windows say
/// "waiting for signal", so both come together and neither before a slow station has had the time to send something.
pub const LOOK_S: f64 = 10.0;
/// The signal has to stand so far over the noise beside it while its key is down, dB: seen by the eye at once and read without trouble. The
/// strongest tenth of the noise alone lies about 7 dB over the middle of it.
pub const CLEAR_DB: f64 = 15.0;
/// The key is up when the tone is so far under its level with the key down, dB, and down again at [`DOWN_DB`] under it.
const UP_DB: f64 = 10.0;
const DOWN_DB: f64 = 4.0;
/// So many times the key went down in [`LOOK_S`]. The rows are 128 ms long and show the gaps between words, letters and long elements: any text has
/// more of them, a carrier has none and a fading one few.
const LEAST_KEYED: usize = 5;
/// The noise beside the tone is the middle of the bins from here to there on both sides of it, in the same row: a click lifts them all, so it is no signal.
const BESIDE: std::ops::RangeInclusive<usize> = 6..=30;
/// The strongest bin within [`ROAM`] bins of the tone is the tone itself in this share of the strong rows. Noise that a narrow filter of the receiver
/// lets through stands over the noise beside it as a signal does, but it wanders: measured at most 0.82 (50 Hz wide), a station at least 0.97.
const STEADY: f64 = 0.9;
const ROAM: usize = 6;
/// A strong row: so near under the level that a tenth of the rows reach, dB.
const STRONG_DB: f64 = 4.0;
/// The tone that was named stays named while a keyed one is so near, Hz, and so long after it was last found, s: while the other station
/// of the contact sends the line neither goes nor changes (its trace is still in the picture), and a screen reader says it once.
const SAME_HZ: f64 = 30.0;
const HOLD_S: f64 = 10.0;
/// Of the clear signals those within so many dB of the strongest are alike to the eye: of them the one nearest to the decoder is named.
const ALIKE_DB: f64 = 10.0;
/// The rows of [`HOLD_S`].
const HOLD_ROWS: u64 = (HOLD_S * 8000.0 / SPEC_HOP as f64) as u64;
/// The rows of [`LOOK_S`].
const ROWS: usize = (LOOK_S * 8000.0 / SPEC_HOP as f64) as usize;
/// The answer is made new once in so many rows, about a second.
const EVERY: u64 = 31;

/// The last rows of the picture and the tones that were found keyed in them.
#[derive(Clone, Debug, Default)]
pub struct Keyed {
    rows: VecDeque<Vec<f32>>,
    /// Rows seen, and at which of them the list was made.
    n: u64,
    made_at: Option<u64>,
    /// The keyed tones, Hz, and how far they stand over the noise, dB.
    found: Vec<(f64, f64)>,
    /// The tone that was named last, Hz, and at which row it was last found.
    named: Option<(f64, u64)>,
}

impl Keyed {
    /// Keeps one spectrum row (linear power bins; a short row is ignored).
    pub fn push_row(&mut self, power: &[f32]) {
        if power.len() < SPEC_BINS {
            return;
        }
        let mut row = if self.rows.len() >= ROWS {
            self.rows.pop_front().unwrap_or_default()
        } else {
            Vec::with_capacity(SPEC_BINS)
        };
        row.clear();
        row.extend_from_slice(&power[..SPEC_BINS]);
        self.rows.push_back(row);
        self.n += 1;
    }

    /// Forgets everything: the band moved, or another source.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// A clear keyed signal among the `tracks` (Hz) that is more than `reach_hz` from `tone_hz` and lies in the part of the picture that is `shown`
    /// (its edges, Hz), Hz: the one that was named last while it is there and [`HOLD_S`] longer, else the nearest of the strong ones ([`ALIKE_DB`]). `None` before [`LOOK_S`]
    /// were heard, without one, and while one is keyed within `reach_hz`: that is the one the decoder listens to.
    pub fn elsewhere(
        &mut self,
        tracks: &[f64],
        tone_hz: f64,
        reach_hz: f64,
        shown: (f64, f64),
    ) -> Option<f64> {
        if self.rows.len() < ROWS {
            return None;
        }
        if self.made_at.is_none_or(|at| self.n - at >= EVERY) {
            self.made_at = Some(self.n);
            self.found = tracks
                .iter()
                .filter_map(|&hz| self.keyed_db(hz).map(|db| (hz, db)))
                .collect();
        }
        let near = |hz: f64| (hz - tone_hz).abs() <= reach_hz;
        if self.found.iter().any(|f| near(f.0)) {
            self.named = None;
            return None;
        }
        let made_at = self.made_at.unwrap_or(self.n);
        let fits = |hz: f64| !near(hz) && (shown.0..=shown.1).contains(&hz);
        if let Some((hz, seen)) = self.named.filter(|n| fits(n.0)) {
            if self.found.iter().any(|f| (f.0 - hz).abs() <= SAME_HZ) {
                self.named = Some((hz, made_at));
                return Some(hz);
            }
            if self.n - seen < HOLD_ROWS {
                return Some(hz);
            }
        }
        let there = || self.found.iter().filter(|f| fits(f.0));
        let most = there().map(|f| f.1).fold(f64::NEG_INFINITY, f64::max);
        let away = |f: &&(f64, f64)| (f.0 - tone_hz).abs();
        let nearest = there()
            .filter(|f| f.1 >= most - ALIKE_DB)
            .min_by(|a, b| away(a).total_cmp(&away(b)));
        self.named = nearest.map(|f| (f.0, made_at));
        self.named.map(|n| n.0)
    }

    /// How far the tone at `hz` stands over the noise with its key down, dB, when it is clear and keyed.
    fn keyed_db(&self, hz: f64) -> Option<f64> {
        let bin = (hz / SPEC_BIN_HZ).round();
        if !(BESIDE.end() + 1..SPEC_BINS - BESIDE.end() - 1).contains(&(bin as usize)) {
            return None;
        }
        let bin = bin as usize;
        let mut beside = Vec::with_capacity(2 * BESIDE.count());
        let over: Vec<f64> = self
            .rows
            .iter()
            .map(|row| {
                let tone = row[bin - 1..=bin + 1].iter().copied().fold(0.0, f32::max);
                beside.clear();
                beside.extend(BESIDE.flat_map(|d| [row[bin - d], row[bin + d]]));
                let middle = beside.len() / 2;
                let (_, noise, _) = beside.select_nth_unstable_by(middle, f32::total_cmp);
                10.0 * ((f64::from(tone) + 1e-15) / (f64::from(*noise) + 1e-15)).log10()
            })
            .collect();
        let mut sorted = over.clone();
        sorted.sort_by(f64::total_cmp);
        let down_level = sorted[sorted.len() * 9 / 10];
        if down_level < CLEAR_DB {
            return None;
        }
        let (mut down, mut times) = (true, 0);
        for db in over {
            if down && db < down_level - UP_DB {
                down = false;
            } else if !down && db > down_level - DOWN_DB {
                down = true;
                times += 1;
            }
        }
        (times >= LEAST_KEYED && self.steady(bin)).then_some(down_level)
    }

    /// Whether the strong rows around `bin` have their strongest bin there: a tone stays where it is, noise in a narrow filter wanders ([`STEADY`]).
    fn steady(&self, bin: usize) -> bool {
        let strongest = |row: &Vec<f32>| {
            let around = (bin - ROAM..=bin + ROAM).map(|b| (b, row[b]));
            around.fold((bin, 0.0), |best, x| if x.1 > best.1 { x } else { best })
        };
        let peaks: Vec<(usize, f32)> = self.rows.iter().map(strongest).collect();
        let mut levels: Vec<f32> = peaks.iter().map(|p| p.1).collect();
        levels.sort_by(f32::total_cmp);
        let least = f64::from(levels[levels.len() * 9 / 10]) * 10f64.powf(-STRONG_DB / 10.0);
        let strong = peaks.iter().filter(|p| f64::from(p.1) >= least);
        let (mut all, mut here) = (0, 0);
        for p in strong {
            all += 1;
            here += usize::from(p.0.abs_diff(bin) <= 1);
        }
        f64::from(here as u32) >= STEADY * f64::from(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::waterfall::TrackFinder;
    use cw_core::rng::Rng;
    use cw_dsp::spectrum::SpectrumAnalyzer;
    use cw_sim::fading::Fading;
    use cw_sim::keying::Fist;
    use cw_sim::noise::{add_awgn, awgn_sigma};
    use cw_sim::scenario::{Scenario, Station};
    use cw_sim::{render::render, rx::RxParams, tx::TxParams};

    const TEXT: &str = "CQ CQ CQ DE SP9ABC SP9ABC SP9ABC PSE K CQ CQ CQ DE SP9ABC SP9ABC K";
    /// The level of a tone in these tests, and the noise of a band with a station 25 dB over it.
    const LEVEL: f64 = 0.2;

    /// The whole picture is shown.
    const WHOLE: (f64, f64) = (200.0, 3500.0);

    /// What is said at the end of each second of `audio` to a decoder that listens at 600 Hz.
    fn said(audio: &[f32]) -> Vec<Option<f64>> {
        said_at(audio, 600.0)
    }

    fn said_at(audio: &[f32], tone_hz: f64) -> Vec<Option<f64>> {
        let mut rows = SpectrumAnalyzer::new();
        let mut finder = TrackFinder::new();
        let seconds = audio.chunks(8000).map(|second| {
            rows.process(second, &mut |_, power| finder.push_row(power));
            finder.elsewhere(tone_hz, 100.0, WHOLE)
        });
        seconds.collect()
    }

    fn station(hz: f64, wpm: f64, snr_db: f64) -> Vec<f32> {
        let scenario = Scenario {
            seed: 3,
            lead_in_s: 1.0,
            lead_out_s: 1.0,
            min_content_s: 0.0,
            primary: Station {
                text: TEXT.into(),
                fist: Fist::machine(wpm),
                tx: TxParams::clean(hz),
                fading: Fading::None,
            },
            callsigns: vec![],
            snr_db,
            qrm: vec![],
            qrn: vec![],
            carriers: vec![],
            rx: RxParams::default(),
            tune_err_hz: 0.0,
            noise: Default::default(),
        };
        render(&scenario).0
    }

    fn noise(seconds: usize, seed: u64) -> Vec<f32> {
        let mut out = vec![0.0; seconds * 8000];
        add_awgn(&mut out, awgn_sigma(LEVEL, 25.0), &mut Rng::from_seed(seed));
        out
    }

    #[test]
    fn a_clear_station_at_another_tone_is_named_at_slow_and_fast_speeds() {
        for (wpm, hz) in [(8.0, 1100.0), (18.0, 1100.0), (25.0, 400.0), (35.0, 2300.0)] {
            let said = said(&station(hz, wpm, 20.0));
            let first = said.iter().position(Option::is_some);
            let first = first.unwrap_or_else(|| panic!("{wpm} WPM at {hz} Hz: never said"));
            assert!((9..=15).contains(&first), "{wpm} WPM: after {first} s");
            for got in said.iter().flatten() {
                assert!((got - hz).abs() < 10.0, "{wpm} WPM: {got} and not {hz}");
            }
        }
    }

    #[test]
    fn a_station_at_the_tone_of_the_decoder_is_not_elsewhere() {
        for hz in [600.0, 660.0] {
            assert!(said(&station(hz, 18.0, 20.0)).iter().all(Option::is_none));
        }
        // two stations: the decoder has one of them, the other is no news
        let (here, there) = (station(600.0, 18.0, 20.0), station(1100.0, 18.0, 20.0));
        let both: Vec<f32> = here.iter().zip(&there).map(|(a, b)| a + b).collect();
        assert!(said(&both).iter().all(Option::is_none));
        // the operator clicked it
        assert!(said_at(&there, 1100.0).iter().all(Option::is_none));
    }

    #[test]
    fn a_station_that_the_eye_hardly_sees_is_not_named() {
        assert!(said(&station(1100.0, 18.0, -14.0))
            .iter()
            .all(Option::is_none));
    }

    #[test]
    fn noise_alone_says_nothing() {
        for seed in 1..=10 {
            let said = said(&noise(60, seed));
            assert!(said.iter().all(Option::is_none), "seed {seed}: {said:?}");
        }
    }

    #[test]
    fn a_carrier_says_nothing_steady_or_fading() {
        // steady, and with a fading of 20 dB every 3 s and every 7 s
        for period_s in [f64::INFINITY, 3.0, 7.0] {
            let mut audio = noise(60, 5);
            for (n, x) in audio.iter_mut().enumerate() {
                let t = n as f64 / 8000.0;
                let fade = 0.55 + 0.45 * (std::f64::consts::TAU * t / period_s).cos();
                *x += (LEVEL * fade * (std::f64::consts::TAU * 1100.0 * t).sin()) as f32;
            }
            let said = said(&audio);
            assert!(said.iter().all(Option::is_none), "{period_s} s: {said:?}");
        }
    }

    #[test]
    fn clicks_say_nothing_alone_or_in_a_series() {
        // a click of the switch of a lamp once, an electric fence, a series of six a second; 2 ms long and as loud as the input takes
        for every_s in [40.0, 1.3, 0.17] {
            let mut audio = noise(60, 6);
            let mut at = 3.0;
            while at < 59.0 {
                let from = (at * 8000.0) as usize;
                for (k, x) in audio[from..from + 16].iter_mut().enumerate() {
                    *x += if k % 2 == 0 { 0.9 } else { -0.6 } * (1.0 - k as f32 / 16.0);
                }
                at += every_s;
            }
            let said = said(&audio);
            assert!(said.iter().all(Option::is_none), "{every_s} s: {said:?}");
        }
    }

    #[test]
    fn a_moved_band_starts_again_and_short_rows_are_ignored() {
        let mut rows = SpectrumAnalyzer::new();
        let mut finder = TrackFinder::new();
        rows.process(&station(1100.0, 18.0, 20.0)[..160_000], &mut |_, p| {
            finder.push_row(p);
        });
        assert!(finder.elsewhere(600.0, 100.0, WHOLE).is_some());
        finder.shift(300.0);
        assert_eq!(finder.elsewhere(600.0, 100.0, WHOLE), None);
        finder.leave();
        assert_eq!(finder.elsewhere(600.0, 100.0, WHOLE), None);
        let mut keyed = Keyed::default();
        keyed.push_row(&[1.0; 10]);
        keyed.clear();
        assert_eq!(keyed.elsewhere(&[1100.0], 600.0, 100.0, WHOLE), None);
    }

    #[test]
    fn static_crashes_say_nothing() {
        for rate_hz in [0.5, 2.0, 6.0] {
            let mut audio = noise(60, 7);
            let crashes = cw_sim::noise::Qrn::Crashes {
                rate_hz,
                dur_ms_min: 5.0,
                dur_ms_max: 120.0,
                level_db: 40.0,
            };
            let mut rng = Rng::from_seed(8);
            cw_sim::noise::add_qrn(&mut audio, &crashes, awgn_sigma(LEVEL, 25.0), &mut rng);
            let said = said(&audio);
            assert!(said.iter().all(Option::is_none), "{rate_hz} Hz: {said:?}");
        }
    }

    /// Noise as a receiver filter lets it through: `bw_hz` wide around 800 Hz.
    fn filtered_noise(bw_hz: f64, seconds: usize, seed: u64) -> Vec<f32> {
        let mut audio = noise(seconds, seed);
        through_filter(&mut audio, bw_hz);
        audio
    }

    fn through_filter(audio: &mut [f32], bw_hz: f64) {
        let rx = RxParams {
            filter: Some(cw_sim::rx::RxFilter {
                center_hz: 800.0,
                width_hz: bw_hz,
            }),
            ..RxParams::default()
        };
        cw_sim::rx::apply_rx(audio, &rx);
    }

    #[test]
    fn noise_in_a_narrow_filter_says_nothing_and_a_station_in_it_is_named() {
        for bw_hz in [50.0, 100.0, 150.0, 250.0, 500.0] {
            for seed in 1..=4 {
                let said = said(&filtered_noise(bw_hz, 60, seed));
                assert!(said.iter().all(Option::is_none), "{bw_hz} Hz, seed {seed}");
            }
            let mut there = station(800.0, 18.0, 0.0);
            through_filter(&mut there, bw_hz);
            let said = said(&there);
            assert!(said.iter().any(Option::is_some), "{bw_hz} Hz: never said");
            for got in said.iter().flatten() {
                assert!((got - 800.0).abs() < 10.0, "{bw_hz} Hz: {got}");
            }
        }
    }

    #[test]
    fn only_a_tone_that_the_picture_shows_is_named() {
        let mut rows = SpectrumAnalyzer::new();
        let mut finder = TrackFinder::new();
        let both: Vec<f32> = station(2300.0, 18.0, 20.0)
            .iter()
            .zip(&station(1100.0, 18.0, 6.0))
            .map(|(a, b)| a + b)
            .collect();
        rows.process(&both[..160_000], &mut |_, p| finder.push_row(p));
        let mut named = |shown| finder.elsewhere(600.0, 100.0, shown).map(|hz| hz.round());
        let near = |got: Option<f64>, hz: f64| got.is_some_and(|g| (g - hz).abs() < 10.0);
        assert!(near(named(WHOLE), 1100.0) || near(named(WHOLE), 2300.0));
        assert!(near(named((200.0, 2000.0)), 1100.0));
        assert!(near(named((2000.0, 3500.0)), 2300.0));
        assert_eq!(named((300.0, 1000.0)), None);
    }

    /// B11 of the second UX review: with a strong station right beside the listening the line sent the operator across the band to another one.
    #[test]
    fn of_the_strong_stations_the_nearest_is_named_and_a_weak_one_does_not_count() {
        let (near, far) = (station(760.0, 18.0, 40.0), station(1900.0, 18.0, 40.0));
        // as strong as the far one, and 14 dB under it (still clear)
        for (gain, hz) in [(1.0, 760.0), (0.2, 1900.0)] {
            let mut audio = noise(20, 4);
            for (i, x) in audio.iter_mut().enumerate() {
                *x += gain * near[i] + far[i];
            }
            let got = said(&audio).into_iter().flatten().next();
            assert!(
                got.is_some_and(|g| (g - hz).abs() < 10.0),
                "{gain}: {got:?}"
            );
        }
    }

    /// Two stations that call in turns, a little louder one or the other: the line keeps the first one, over the breaks between its calls too.
    #[test]
    fn the_named_tone_stays_between_the_calls_and_goes_after_the_last() {
        let mut audio = noise(100, 9);
        let calls = [(1100.0, 1.0), (1500.0, 1.4), (1100.0, 0.8), (1500.0, 1.6)];
        // each calls for 12 s and is silent for 12 s; the last sound is at 73 s
        for turn in 0..6 {
            let (hz, gain) = calls[turn % 4];
            let call = station(hz, 25.0, 40.0);
            let from = (1 + turn * 12) * 8000;
            for (x, c) in audio[from..from + 96_000].iter_mut().zip(&call) {
                *x += (gain * f64::from(*c)) as f32;
            }
        }
        let said = said(&audio);
        let first = said.iter().position(Option::is_some).unwrap();
        let last = said.iter().rposition(Option::is_some).unwrap();
        let hz = said[first];
        assert!(hz.is_some_and(|h| (h - 1100.0).abs() < 10.0), "{said:?}");
        assert!(said[first..60].iter().all(|s| *s == hz), "{said:?}");
        assert!((73..=92).contains(&last), "{last} s: {said:?}");
    }

    /// RTTY beside the tone is a clear keyed signal too; the line keeps to one of its two tones.
    #[test]
    fn the_two_tones_of_rtty_do_not_take_turns() {
        let mut audio = noise(60, 10);
        let mut rng = Rng::from_seed(11);
        let (mut phase, mut mark) = (0.0f64, true);
        for (n, x) in audio.iter_mut().enumerate() {
            if n.is_multiple_of(176) {
                mark = rng.next_u64().is_multiple_of(2); // 45.45 Bd
            }
            phase += std::f64::consts::TAU * if mark { 2125.0 } else { 2295.0 } / 8000.0;
            *x += (LEVEL * phase.sin()) as f32;
        }
        let mut named: Vec<f64> = said(&audio).into_iter().flatten().collect();
        named.dedup();
        assert_eq!(named.len(), 1, "{named:?}");
    }
}
