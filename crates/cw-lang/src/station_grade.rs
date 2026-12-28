//! The signal of the "Stations" card of the Learn area (M49, T49.8): for every open channel a green, yellow or red light that says
//! whether the station suits the skill of the learner. The rule is one pure function of the speed (`ChannelInfo.wpm`), the strength
//! (`ChannelInfo.snr_db`) and the limits of the learner; both editions use it (the program directly, the page through the session).
//!
//! The rule (written before the code and the measurement in `docs/QUESTIONS.md`, entry "T49.8: reguła sygnalizatora „Stacje”"):
//! - speed: green up to the maximum speed `W`, yellow up to `1,25 · W`, red above;
//! - strength: green from [`S5_DB`] (the least `snr_db` at which the neural decoder's CER is at most 5 %), yellow from [`S10_DB`] (CER at
//!   most 10 %), red below (the measurement is `docs/results/t498-progi-sygnalizatora.md`);
//! - the light of a station is the worse of the two; without a reading of the speed or of the strength it is grey ("?");
//! - a light changes only after [`CONFIRM_STATUSES`] consecutive statuses (1,5 s) with the new light, so it does not flicker;
//! - the word beside the light ([`reach`]) and the reason are those of the reading the light stands for, never of a newer one that
//!   the light has not followed yet (T67.33a: a green "OK" stood beside "too weak"). The numbers of a row are always the newest.
//!
//! The text of a station is never part of this: the card shows frequency, speed and strength only.

use std::collections::BTreeMap;

/// The least `snr_db` of a channel (peak to floor of its track, dB) at which the CER of the neural decoder `cw-v1-s-v6` is at most
/// 5 % (the harsher of machine and hand keying, `docs/results/t498-progi-sygnalizatora.md`): from here the strength is green.
pub const S5_DB: f32 = 11.7;
/// The same for a CER of at most 10 %: from here the strength is yellow.
pub const S10_DB: f32 = 10.8;
/// The speed up to `BORDER_WPM_FACTOR` times the maximum speed is yellow.
pub const BORDER_WPM_FACTOR: f32 = 1.25;
/// A light changes after this many consecutive statuses (one every 0,5 s) with the new light.
pub const CONFIRM_STATUSES: u8 = 3;
/// The range of the maximum speed the learner can set, WPM.
pub const MAX_WPM_RANGE: (f32, f32) = (5.0, 60.0);
/// The range of the minimum strength the learner can set, dB.
pub const MIN_SNR_RANGE: (f32, f32) = (0.0, 40.0);

/// The three levels of skill: the maximum speed a learner reads comfortably.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// 10 WPM.
    Beginner,
    /// 18 WPM (the default).
    Intermediate,
    /// 28 WPM.
    Advanced,
}

impl Level {
    /// The levels in the order of the buttons.
    pub const ALL: [Level; 3] = [Level::Beginner, Level::Intermediate, Level::Advanced];

    /// The maximum speed of the level, WPM.
    pub fn max_wpm(self) -> f32 {
        match self {
            Level::Beginner => 10.0,
            Level::Intermediate => 18.0,
            Level::Advanced => 28.0,
        }
    }

    /// The stored name.
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Beginner => "beginner",
            Level::Intermediate => "intermediate",
            Level::Advanced => "advanced",
        }
    }

    /// Parses a stored name; `None` for anything else.
    pub fn parse(s: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|l| l.as_str() == s)
    }
}

/// The limits of the learner: the maximum speed and the minimum strength (the lower bound of green).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// The fastest speed read comfortably, WPM.
    pub max_wpm: f32,
    /// The weakest strength that is green, dB; yellow reaches [`S5_DB`]` - `[`S10_DB`] below it.
    pub min_snr_db: f32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits::of_level(Level::Intermediate)
    }
}

impl Limits {
    /// The limits of a level: its speed and the strength of [`S5_DB`].
    pub fn of_level(level: Level) -> Limits {
        Limits {
            max_wpm: level.max_wpm(),
            min_snr_db: S5_DB,
        }
    }

    /// The limits with numbers that are not finite replaced by the defaults and the rest put into [`MAX_WPM_RANGE`] and [`MIN_SNR_RANGE`].
    pub fn sanitized(self) -> Limits {
        let d = Limits::default();
        let fix = |v: f32, dflt: f32, (lo, hi): (f32, f32)| {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                dflt
            }
        };
        Limits {
            max_wpm: fix(self.max_wpm, d.max_wpm, MAX_WPM_RANGE),
            min_snr_db: fix(self.min_snr_db, d.min_snr_db, MIN_SNR_RANGE),
        }
    }

    /// The level these limits are exactly, if any (a manual correction is no level).
    pub fn level(&self) -> Option<Level> {
        Level::ALL.into_iter().find(|l| {
            (self.max_wpm - l.max_wpm()).abs() < 1e-3 && (self.min_snr_db - S5_DB).abs() < 1e-3
        })
    }

    /// The lower bound of yellow strength: the minimum strength less the distance between [`S5_DB`] and [`S10_DB`] (exactly [`S10_DB`]
    /// for the default minimum).
    pub fn border_snr_db(&self) -> f32 {
        if self.min_snr_db == S5_DB {
            S10_DB
        } else {
            self.min_snr_db - (S5_DB - S10_DB)
        }
    }

    /// The highest speed that is yellow, WPM.
    pub fn border_wpm(&self) -> f32 {
        self.max_wpm * BORDER_WPM_FACTOR
    }
}

/// How one of the two measures stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// There is no reading.
    Unknown,
    /// Within the limit.
    Ok,
    /// Slightly beyond the limit.
    Borderline,
    /// Far beyond the limit.
    Bad,
}

impl Part {
    /// The name the page gets.
    pub fn as_str(self) -> &'static str {
        match self {
            Part::Unknown => "unknown",
            Part::Ok => "ok",
            Part::Borderline => "borderline",
            Part::Bad => "bad",
        }
    }
}

/// The light of a station.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grade {
    /// Grey "?": no reading of the speed or of the strength yet.
    Unknown,
    /// Green "OK".
    Ok,
    /// Yellow "borderline".
    Borderline,
    /// Red "too hard".
    Hard,
}

impl Grade {
    /// The name the page gets (`unknown`, `ok`, `borderline`, `hard`).
    pub fn as_str(self) -> &'static str {
        match self {
            Grade::Unknown => "unknown",
            Grade::Ok => "ok",
            Grade::Borderline => "borderline",
            Grade::Hard => "hard",
        }
    }
}

/// The two measures and the light they give (before the confirmation of [`StationBoard`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// The light.
    pub grade: Grade,
    /// The speed.
    pub tempo: Part,
    /// The strength.
    pub strength: Part,
}

/// What a station is for the learner, in a word beside the light (M66, T66.8a): within reach, too fast, too weak or both. A part that is
/// beyond the limit, even slightly, counts; with no reading of either part there is no word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Speed and strength are within the level.
    InReach,
    /// The speed is above the limit.
    TooFast,
    /// The strength is below the threshold.
    TooWeak,
    /// Both.
    Both,
}

/// The [`Reach`] of a verdict; `None` while the light is grey (no reading).
pub fn reach(v: &Verdict) -> Option<Reach> {
    if v.grade == Grade::Unknown {
        return None;
    }
    Some(match (v.tempo != Part::Ok, v.strength != Part::Ok) {
        (false, false) => Reach::InReach,
        (true, false) => Reach::TooFast,
        (false, true) => Reach::TooWeak,
        (true, true) => Reach::Both,
    })
}

/// The rule: the speed and the strength against the limits, the worse of the two. A reading that is missing or not finite makes the
/// light grey.
pub fn assess(limits: &Limits, wpm: Option<f32>, snr_db: Option<f32>) -> Verdict {
    let tempo = match wpm.filter(|w| w.is_finite()) {
        None => Part::Unknown,
        Some(w) if w <= limits.max_wpm => Part::Ok,
        Some(w) if w <= limits.border_wpm() => Part::Borderline,
        Some(_) => Part::Bad,
    };
    let strength = match snr_db.filter(|s| s.is_finite()) {
        None => Part::Unknown,
        Some(s) if s >= limits.min_snr_db => Part::Ok,
        Some(s) if s >= limits.border_snr_db() => Part::Borderline,
        Some(_) => Part::Bad,
    };
    let grade = if tempo == Part::Unknown || strength == Part::Unknown {
        Grade::Unknown
    } else if tempo == Part::Bad || strength == Part::Bad {
        Grade::Hard
    } else if tempo == Part::Borderline || strength == Part::Borderline {
        Grade::Borderline
    } else {
        Grade::Ok
    };
    Verdict {
        grade,
        tempo,
        strength,
    }
}

/// One row of the card.
#[derive(Clone, Debug, PartialEq)]
pub struct Station {
    /// The channel (the one that reveals the text when picked).
    pub channel: u32,
    /// The frequency of the channel, Hz.
    pub freq_hz: f64,
    /// The speed, if read.
    pub wpm: Option<f32>,
    /// The strength, dB, if read.
    pub snr_db: Option<f32>,
    /// The light that is shown (after the confirmation of three statuses).
    pub grade: Grade,
    /// The two measures of the reading that the light stands for: the latest one with this light (for the word and the reason).
    pub verdict: Verdict,
    /// The speed of that reading, WPM (the number of the reason).
    pub read_wpm: Option<f32>,
    /// The strength of that reading, dB.
    pub read_snr_db: Option<f32>,
}

#[derive(Clone, Debug)]
struct Entry {
    freq_hz: f64,
    wpm: Option<f32>,
    snr_db: Option<f32>,
    /// The reading that the light stands for: its verdict, speed and strength.
    shown: Verdict,
    read: (Option<f32>, Option<f32>),
    /// A different light seen in consecutive statuses and how many times.
    pending: Option<(Grade, u8)>,
}

/// The stations of the open channels with the hysteresis of the light.
#[derive(Clone, Debug, Default)]
pub struct StationBoard {
    limits: Limits,
    chans: BTreeMap<u32, Entry>,
}

impl StationBoard {
    /// An empty board with limits.
    pub fn new(limits: Limits) -> Self {
        StationBoard {
            limits: limits.sanitized(),
            chans: BTreeMap::new(),
        }
    }

    /// The limits in force.
    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Changes the limits; the lights follow them at once (the learner asked for it), without waiting for three statuses.
    pub fn set_limits(&mut self, limits: Limits) {
        let limits = limits.sanitized();
        if limits == self.limits {
            return;
        }
        self.limits = limits;
        for e in self.chans.values_mut() {
            e.shown = assess(&limits, e.wpm, e.snr_db);
            e.read = (e.wpm, e.snr_db);
            e.pending = None;
        }
    }

    /// A status of the engine: `(channel, frequency, speed, strength)` of the open channels. Channels that are not in it are forgotten; a new
    /// channel gets its light at once, a known one changes its light after [`CONFIRM_STATUSES`] consecutive statuses with the new light.
    /// The verdict (word and reason) changes together with the light; while the light stays, it follows each status.
    pub fn on_status(
        &mut self,
        channels: impl IntoIterator<Item = (u32, f64, Option<f32>, Option<f32>)>,
    ) {
        let mut seen = Vec::new();
        for (id, freq_hz, wpm, snr_db) in channels {
            seen.push(id);
            let verdict = assess(&self.limits, wpm, snr_db);
            match self.chans.get_mut(&id) {
                None => {
                    self.chans.insert(
                        id,
                        Entry {
                            freq_hz,
                            wpm,
                            snr_db,
                            shown: verdict,
                            read: (wpm, snr_db),
                            pending: None,
                        },
                    );
                }
                Some(e) => {
                    e.freq_hz = freq_hz;
                    e.wpm = wpm;
                    e.snr_db = snr_db;
                    if verdict.grade == e.shown.grade {
                        e.shown = verdict;
                        e.read = (wpm, snr_db);
                        e.pending = None;
                    } else {
                        let n = match e.pending {
                            Some((g, n)) if g == verdict.grade => n + 1,
                            _ => 1,
                        };
                        if n >= CONFIRM_STATUSES {
                            e.shown = verdict;
                            e.read = (wpm, snr_db);
                            e.pending = None;
                        } else {
                            e.pending = Some((verdict.grade, n));
                        }
                    }
                }
            }
        }
        self.chans.retain(|id, _| seen.contains(id));
    }

    /// The rows of the card, by frequency (then channel).
    pub fn stations(&self) -> Vec<Station> {
        let mut v: Vec<Station> = self
            .chans
            .iter()
            .map(|(&channel, e)| Station {
                channel,
                freq_hz: e.freq_hz,
                wpm: e.wpm,
                snr_db: e.snr_db,
                grade: e.shown.grade,
                verdict: e.shown,
                read_wpm: e.read.0,
                read_snr_db: e.read.1,
            })
            .collect();
        v.sort_by(|a, b| {
            a.freq_hz
                .total_cmp(&b.freq_hz)
                .then(a.channel.cmp(&b.channel))
        });
        v
    }

    /// Forgets all stations (a new session); the limits stay.
    pub fn clear(&mut self) {
        self.chans.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lim() -> Limits {
        Limits::default()
    }

    #[test]
    fn the_speed_is_green_up_to_the_limit_yellow_up_to_a_quarter_more_and_red_above() {
        let l = lim();
        assert_eq!(l.max_wpm, 18.0);
        let g = |w: f32| assess(&l, Some(w), Some(30.0)).grade;
        assert_eq!(g(18.0), Grade::Ok);
        assert_eq!(g(18.01), Grade::Borderline);
        assert_eq!(g(22.5), Grade::Borderline);
        assert_eq!(g(22.51), Grade::Hard);
    }

    #[test]
    fn the_strength_is_green_from_s5_yellow_from_s10_and_red_below() {
        let l = lim();
        let g = |s: f32| assess(&l, Some(10.0), Some(s)).grade;
        assert_eq!(g(S5_DB), Grade::Ok);
        assert_eq!(g(S5_DB - 0.01), Grade::Borderline);
        assert_eq!(g(S10_DB), Grade::Borderline);
        assert_eq!(g(S10_DB - 0.01), Grade::Hard);
    }

    #[test]
    fn the_worse_of_the_two_counts_and_a_missing_reading_is_grey() {
        let l = lim();
        // red wins over yellow, yellow over green
        assert_eq!(assess(&l, Some(40.0), Some(11.0)).grade, Grade::Hard);
        assert_eq!(assess(&l, Some(20.0), Some(30.0)).grade, Grade::Borderline);
        let v = assess(&l, Some(20.0), Some(5.0));
        assert_eq!(
            (v.tempo, v.strength, v.grade),
            (Part::Borderline, Part::Bad, Grade::Hard)
        );
        for (w, s) in [
            (None, Some(30.0)),
            (Some(10.0), None),
            (None, None),
            (Some(f32::NAN), Some(30.0)),
        ] {
            assert_eq!(assess(&l, w, s).grade, Grade::Unknown);
        }
    }

    #[test]
    fn a_manual_correction_moves_both_bounds_of_the_strength() {
        let l = Limits {
            max_wpm: 12.0,
            min_snr_db: 20.0,
        };
        assert_eq!(l.level(), None);
        assert_eq!(assess(&l, Some(12.0), Some(20.0)).grade, Grade::Ok);
        // the yellow part is as wide as between S5 and S10
        assert_eq!(assess(&l, Some(12.0), Some(19.5)).grade, Grade::Borderline);
        assert_eq!(assess(&l, Some(12.0), Some(19.0)).grade, Grade::Hard);
        assert_eq!(
            Limits::of_level(Level::Advanced).level(),
            Some(Level::Advanced)
        );
        assert_eq!(
            Limits {
                max_wpm: f32::NAN,
                min_snr_db: 500.0
            }
            .sanitized(),
            Limits {
                max_wpm: 18.0,
                min_snr_db: 40.0
            }
        );
    }

    #[test]
    fn a_light_changes_after_three_statuses_in_a_row_and_a_new_channel_has_its_light_at_once() {
        let mut b = StationBoard::new(lim());
        let ok = (7u32, 600.0, Some(15.0f32), Some(25.0f32));
        let hard = (7u32, 600.0, Some(40.0f32), Some(25.0f32));
        b.on_status([ok]);
        assert_eq!(b.stations()[0].grade, Grade::Ok);
        // two red statuses are not enough, a green one in between starts the count again
        b.on_status([hard]);
        b.on_status([hard]);
        assert_eq!(b.stations()[0].grade, Grade::Ok);
        b.on_status([ok]);
        b.on_status([hard]);
        b.on_status([hard]);
        assert_eq!(b.stations()[0].grade, Grade::Ok);
        b.on_status([hard]);
        assert_eq!(b.stations()[0].grade, Grade::Hard);
        assert_eq!(b.stations()[0].verdict.tempo, Part::Bad);
        // a channel that is not in the status is gone
        b.on_status([(8, 700.0, None, None)]);
        let s = b.stations();
        assert_eq!((s.len(), s[0].channel, s[0].grade), (1, 8, Grade::Unknown));
    }

    #[test]
    fn the_word_and_the_reason_are_of_the_reading_the_light_stands_for() {
        let mut b = StationBoard::new(lim());
        let status = |wpm: f32, snr: f32| (7u32, 600.0, Some(wpm), Some(snr));
        let row = |b: &StationBoard| {
            let s = b.stations().remove(0);
            (s.grade, reach(&s.verdict), s.read_snr_db, s.snr_db)
        };
        b.on_status([status(15.0, 25.0)]);
        // the strength falls under the limit: the number is new at once, the word waits with the light
        for _ in 1..CONFIRM_STATUSES {
            b.on_status([status(15.0, 9.5)]);
            let held = (Grade::Ok, Some(Reach::InReach), Some(25.0), Some(9.5));
            assert_eq!(row(&b), held);
        }
        b.on_status([status(15.0, 9.5)]);
        let weak = (Grade::Hard, Some(Reach::TooWeak), Some(9.5), Some(9.5));
        assert_eq!(row(&b), weak);
        // and back: no reason with a number that is within the limit
        b.on_status([status(15.0, 25.0)]);
        let held = (Grade::Hard, Some(Reach::TooWeak), Some(9.5), Some(25.0));
        assert_eq!(row(&b), held);
        // the same light for another reason needs no waiting
        b.on_status([status(40.0, 25.0)]);
        let fast = (Grade::Hard, Some(Reach::TooFast), Some(25.0), Some(25.0));
        assert_eq!(row(&b), fast);
        // a strength that swings round the limit never shows a light and a word that disagree
        for k in 0..20 {
            b.on_status([status(15.0, if k % 2 == 0 { 9.5 } else { 25.0 })]);
            let (grade, word, ..) = row(&b);
            assert_eq!(grade == Grade::Ok, word == Some(Reach::InReach), "{k}");
        }
    }

    #[test]
    fn names_round_trip_and_a_new_session_forgets_the_stations() {
        for l in Level::ALL {
            assert_eq!(Level::parse(l.as_str()), Some(l));
        }
        assert_eq!(Level::parse("expert"), None);
        assert_eq!(
            [Grade::Unknown, Grade::Ok, Grade::Borderline, Grade::Hard].map(Grade::as_str),
            ["unknown", "ok", "borderline", "hard"]
        );
        assert_eq!(
            [Part::Unknown, Part::Ok, Part::Borderline, Part::Bad].map(Part::as_str),
            ["unknown", "ok", "borderline", "bad"]
        );
        assert!((lim().border_wpm() - 22.5).abs() < 1e-4);
        assert!((lim().border_snr_db() - S10_DB).abs() < 1e-4);
        let mut b = StationBoard::new(Limits::of_level(Level::Beginner));
        b.on_status([(1, 600.0, Some(8.0), Some(30.0))]);
        b.clear();
        assert!(b.stations().is_empty());
        assert_eq!(
            b.limits(),
            Limits::of_level(Level::Beginner),
            "the limits stay"
        );
    }

    #[test]
    fn new_limits_apply_at_once_and_the_rows_are_sorted_by_frequency() {
        let mut b = StationBoard::new(lim());
        b.on_status([
            (1, 900.0, Some(25.0), Some(30.0)),
            (2, 500.0, Some(10.0), Some(30.0)),
        ]);
        assert_eq!(
            b.stations().iter().map(|s| s.channel).collect::<Vec<_>>(),
            [2, 1]
        );
        assert_eq!(b.stations()[1].grade, Grade::Hard);
        b.set_limits(Limits::of_level(Level::Advanced));
        assert_eq!(b.stations()[1].grade, Grade::Ok);
    }

    #[test]
    fn the_reach_word_follows_the_two_parts_and_is_none_for_a_grey_light() {
        let lim = Limits::default();
        let w = lim.max_wpm;
        let ok_snr = lim.min_snr_db + 5.0;
        assert_eq!(
            reach(&assess(&lim, Some(w - 2.0), Some(ok_snr))),
            Some(Reach::InReach)
        );
        assert_eq!(
            reach(&assess(&lim, Some(w + 20.0), Some(ok_snr))),
            Some(Reach::TooFast)
        );
        assert_eq!(
            reach(&assess(&lim, Some(w - 2.0), Some(lim.min_snr_db - 20.0))),
            Some(Reach::TooWeak)
        );
        assert_eq!(
            reach(&assess(&lim, Some(w + 20.0), Some(lim.min_snr_db - 20.0))),
            Some(Reach::Both)
        );
        assert_eq!(reach(&assess(&lim, None, Some(ok_snr))), None);
    }
}
