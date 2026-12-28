//! The decoding and playback of an open IQ file as the window drives them (T43.4c, M43): [`IqBar`] starts and stops the run
//! ([`crate::iqrun::IqRun`]), turns its events into a playback plan ([`cw_iq::play::Plan`]) and hands them to the [`AppState`] at the
//! pace the user chose ([`Speed`]), never past the time up to which the decoder has the text final. No drawing here: the bar of
//! the view (`wide_wf_ui`) calls it, and the tests drive it with a clock.

use crate::iqplay;
use crate::iqrun::{IqRun, RunPhase, RunView};
use crate::state::AppState;
use cw_decode::Model;
use cw_iq::job::JobOptions;
use cw_iq::play::{Plan, Player};
use std::path::PathBuf;
use std::sync::Arc;

/// Seconds the playback stays behind the decoder's frontier: a revision of a transmission can still change the text there.
pub const FRONTIER_MARGIN_S: f64 = 3.0;

/// How often (seconds of the UI clock) the plan is made again while the decoding goes on.
const REPLAN_EVERY_S: f64 = 2.0;

/// The pace of the playback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    /// Real time.
    X1,
    /// Twice as fast.
    X2,
    /// Five times as fast.
    X5,
    /// Ten times as fast.
    X10,
    /// Everything that is decoded at once.
    Whole,
}

impl Speed {
    /// The speeds in the order of the control.
    pub const ALL: [Speed; 5] = [Speed::X1, Speed::X2, Speed::X5, Speed::X10, Speed::Whole];

    /// File seconds per second of the clock; `None` for [`Speed::Whole`].
    pub fn factor(self) -> Option<f64> {
        match self {
            Speed::X1 => Some(1.0),
            Speed::X2 => Some(2.0),
            Speed::X5 => Some(5.0),
            Speed::X10 => Some(10.0),
            Speed::Whole => None,
        }
    }
}

/// The run and the playback of one open file.
pub struct IqBar {
    /// The run, once started.
    pub run: Option<IqRun>,
    /// The first time of the stretch to decode, as typed (empty = from the start).
    pub from_text: String,
    /// The last time of the stretch, as typed (empty = to the end).
    pub to_text: String,
    /// Only the tracks in this band (baseband Hz, low and high), from a selection drawn in the picture; `None` = the whole band.
    pub band_hz: Option<(f64, f64)>,
    /// The playback runs.
    pub playing: bool,
    /// The pace.
    pub speed: Speed,
    /// The time of the file the playback is at, seconds.
    pub t_s: f64,
    /// The window was given to a live source since the last event handed out: the next playback makes it anew.
    pub detached: bool,
    /// The space bar asked for the same as the play button; the row takes it on its next frame.
    pub toggle_requested: bool,
    /// The centre frequency of the band that the rows have, Hz (`None`: not known); [`IqBar::follow_center`].
    center_hz: Option<f64>,
    /// The one that is in the field now and for how long, seconds.
    center_typed: (Option<f64>, f64),
    planned_center: Option<f64>,
    player: Option<Player>,
    planned_events: usize,
    planned_until: f64,
    since_plan_s: f64,
}

impl Default for IqBar {
    fn default() -> Self {
        IqBar {
            run: None,
            from_text: String::new(),
            to_text: String::new(),
            band_hz: None,
            playing: false,
            speed: Speed::X1,
            t_s: 0.0,
            detached: false,
            toggle_requested: false,
            center_hz: None,
            center_typed: (None, 0.0),
            planned_center: None,
            player: None,
            planned_events: 0,
            planned_until: f64::NEG_INFINITY,
            since_plan_s: f64::INFINITY,
        }
    }
}

/// A time as the fields show it (the same on the page): `m:ss`, or `h:mm:ss` from an hour on; whole seconds.
pub fn time_text(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    let (h, m, ss) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{ss:02}")
    } else {
        format!("{m}:{ss:02}")
    }
}

/// A time typed in the bar: seconds, `m:ss` or `h:mm:ss`; empty is `None`, anything else is an error (`Err`).
pub fn parse_time(text: &str) -> Result<Option<f64>, ()> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let mut total = 0.0;
    let parts: Vec<&str> = t.split(':').collect();
    if parts.len() > 3 {
        return Err(());
    }
    for p in &parts {
        let v: f64 = p.trim().replace(',', ".").parse().map_err(|_| ())?;
        if !v.is_finite() || v < 0.0 {
            return Err(());
        }
        total = total * 60.0 + v;
    }
    Ok(Some(total))
}

/// How long (seconds) the typed centre frequency has to stand before the text takes it: the digits on the way to it are not places on the band.
const CENTER_SETTLE_S: f64 = 0.4;

/// How close (seconds) to the end of what is decoded the playback has to be to count as waiting for it.
const FRONTIER_EPS_S: f64 = 0.25;

/// The playback is at (or within [`FRONTIER_EPS_S`] of) the time `until` it may go to.
fn at_frontier(t_s: f64, until: f64) -> bool {
    until.is_finite() && t_s >= until - FRONTIER_EPS_S
}

/// Whether the sound of a listened track plays: only while the playback runs at 1x and is not at the frontier of the decoding (the bar
/// stops there while the sound would go on, and be tuned back to the bar again and again).
fn sound_allowed(playing: bool, speed: Speed, t_s: f64, until: f64) -> bool {
    playing && speed == Speed::X1 && !at_frontier(t_s, until)
}

impl IqBar {
    /// Starts the scan and decoding of `path` (`stats`: the statistics the index of the file holds) for the typed stretch (a bad or reversed stretch is not started: `Err` with the
    /// reason as a key of the texts).
    pub fn start(
        &mut self,
        path: PathBuf,
        model: Arc<Model>,
        context: Option<cw_engine::ContextConfig>,
        stats: Option<cw_iq::stats::FileStats>,
        jobs: usize,
        state: &mut AppState,
    ) -> Result<(), &'static str> {
        let from = parse_time(&self.from_text).map_err(|()| "iq_run_bad_time")?;
        let to = parse_time(&self.to_text).map_err(|()| "iq_run_bad_time")?;
        if matches!((from, to), (Some(a), Some(b)) if b <= a) {
            return Err("iq_run_bad_time");
        }
        if let Some(r) = &self.run {
            r.abort();
        }
        self.playing = false;
        state.reset_playback();
        self.run = Some(IqRun::start(
            path,
            model,
            context,
            stats,
            JobOptions {
                from_s: from,
                to_s: to,
                band_hz: self.band_hz,
                jobs: jobs.max(1),
                ..JobOptions::default()
            },
        ));
        self.center_hz = self.center_typed.0;
        self.player = None;
        self.planned_events = 0;
        self.planned_until = f64::NEG_INFINITY;
        self.since_plan_s = f64::INFINITY;
        self.t_s = from.unwrap_or(0.0);
        self.playing = false;
        Ok(())
    }

    /// Takes a selection drawn in the picture: the times as the texts of the fields (`m:ss`, the end rounded up), the band as it is.
    pub fn select(&mut self, t: (f64, f64), band: (f64, f64)) {
        self.from_text = time_text(t.0.min(t.1));
        self.to_text = time_text(t.0.max(t.1).ceil());
        self.band_hz = Some((band.0.min(band.1), band.0.max(band.1)));
    }

    /// Back to the whole recording and the whole band.
    pub fn clear_selection(&mut self) {
        self.from_text.clear();
        self.to_text.clear();
        self.band_hz = None;
    }

    /// The window is given to a live source: the playback pauses and, when it goes on, the window is made anew first.
    pub fn detach(&mut self) {
        self.playing = false;
        self.detached = true;
    }

    /// Stops the run (what was decoded stays playable) and the playback.
    pub fn stop(&mut self) {
        if let Some(r) = &self.run {
            // the fields and the frame say what was decoded: up to the time the events were final
            if let Some(v) = self.view().filter(|v| v.phase == RunPhase::Decode) {
                let from = parse_time(&self.from_text).ok().flatten().unwrap_or(0.0);
                if v.frontier_s.is_finite() && v.frontier_s > from {
                    self.to_text = time_text(v.frontier_s.ceil());
                }
            }
            r.abort();
        }
        self.playing = false;
    }

    /// Where the run is.
    pub fn view(&self) -> Option<RunView> {
        self.run.as_ref().map(IqRun::view)
    }

    /// The decoding is going on (the scan or the decoding, not yet ended).
    pub fn running(&self) -> bool {
        self.view()
            .is_some_and(|v| matches!(v.phase, RunPhase::Stats | RunPhase::Scan | RunPhase::Decode))
    }

    /// The time, seconds of the file, up to which the playback may go: the frontier of the decoding minus a margin, and all of it
    /// once the run has ended.
    pub fn playable_until(&self) -> f64 {
        match self.view() {
            Some(v) if v.phase == RunPhase::Decode => (v.frontier_s - FRONTIER_MARGIN_S).max(0.0),
            Some(v) if matches!(v.phase, RunPhase::Done | RunPhase::Aborted) => f64::INFINITY,
            _ => 0.0,
        }
    }

    /// The playback is at the frontier of the decoding and waits for it (the bar stands still, the playback is "running").
    pub fn waiting(&self) -> bool {
        self.playing && at_frontier(self.t_s, self.playable_until())
    }

    /// The sound of a listened track is to play now: the playback runs at 1x and is not waiting at the frontier of the decoding.
    pub fn sound_wanted(&self) -> bool {
        sound_allowed(self.playing, self.speed, self.t_s, self.playable_until())
    }

    /// The fraction of the work done, `0..=1`, with the scan and the decoding as the two halves; `None` without a run.
    pub fn fraction(&self) -> Option<f32> {
        let v = self.view()?;
        let part = if v.progress.1 == 0 {
            0.0
        } else {
            v.progress.0 as f32 / v.progress.1 as f32
        };
        Some(match v.phase {
            RunPhase::Stats => 0.0,
            RunPhase::Scan => 0.5 * part,
            RunPhase::Decode => 0.5 + 0.5 * part,
            _ => 1.0,
        })
    }

    /// The centre frequency of the open file now (its own or the typed one), once per frame, `dt_s` seconds after the last: the rows, the cards and the
    /// tracks take it when it has stood for [`CENTER_SETTLE_S`]. `true` when they do so now.
    pub fn follow_center(&mut self, hz: Option<f64>, dt_s: f64) -> bool {
        if self.center_typed.0 != hz {
            self.center_typed = (hz, 0.0);
        } else {
            self.center_typed.1 += dt_s;
        }
        let takes = self.center_hz != hz && self.center_typed.1 >= CENTER_SETTLE_S;
        if takes {
            self.center_hz = hz;
        }
        takes
    }

    /// Whether a typed centre frequency still waits to be taken (the window then draws the next frame soon).
    pub fn center_waits(&self) -> bool {
        self.center_hz != self.center_typed.0
    }

    /// Makes the plan from the events that are final (up to [`IqBar::playable_until`]) when there are more than the last plan had,
    /// at most every [`REPLAN_EVERY_S`] while the decoding goes on. The state is left as it is: the new player is moved to the
    /// time the old one was at without handing anything out, unless the new plan has events before that time the old one did not (the
    /// window is then emptied and the plan played again up to it).
    fn replan(&mut self, dt_s: f64, max_channels: usize, state: &mut AppState) {
        self.since_plan_s += dt_s;
        let Some(run) = &self.run else {
            return;
        };
        let until = self.playable_until();
        let v = run.view();
        let ended = matches!(v.phase, RunPhase::Done | RunPhase::Aborted);
        let new_data = v.events != self.planned_events || until != self.planned_until;
        // a new centre frequency is a new plan at once, and what was played is given again with it
        let moved = self.planned_center != self.center_hz;
        let early = !moved && self.since_plan_s < REPLAN_EVERY_S;
        if !(new_data || moved) || (!ended && (early || until <= 0.0)) {
            return;
        }
        let events = run.events_until(until);
        let tracks = self.tracks();
        let tx = run.result().map(|(_, r)| r.tx).unwrap_or_default();
        let plan = Plan::build(&events, &tracks, &tx, max_channels);
        match self.player.as_mut() {
            Some(p) => {
                // a revision or a candidate that came late has a time the playback has passed: the window is made anew
                let at = p.at_s();
                if p.replace_plan(plan) || moved {
                    state.reset_playback();
                    p.rewind();
                    iqplay::feed(state, p, at);
                }
            }
            None => self.player = Some(Player::new(plan)),
        }
        self.planned_events = v.events;
        self.planned_until = until;
        self.planned_center = self.center_hz;
        self.since_plan_s = 0.0;
    }

    /// One tick of the clock (`dt_s` seconds since the last): makes a new plan when there is more to play and, when the playback
    /// runs, moves it on at the chosen pace, to the frontier at most, handing the events to `state`.
    pub fn tick(&mut self, dt_s: f64, state: &mut AppState, max_channels: usize) {
        if self.detached {
            self.playing = false;
            return;
        }
        self.replan(dt_s, max_channels, state);
        if !self.playing {
            return;
        }
        let until = self.playable_until();
        let target = match self.speed.factor() {
            Some(f) => (self.t_s + dt_s * f).min(until),
            None => until,
        };
        let end = self
            .player
            .as_ref()
            .map_or(0.0, |p| p.plan().end_s().max(p.plan().start_s()));
        let target = if target.is_finite() { target } else { end };
        if let Some(p) = self.player.as_mut() {
            if target > self.t_s {
                iqplay::feed(state, p, target);
                self.t_s = target;
            }
            if p.finished() && until.is_infinite() && self.t_s >= end {
                self.playing = false;
            }
        }
    }

    /// Plays from the time `t_s` of the file (from the cursor): the window is emptied, the events up to `t_s` are given again and the
    /// playback starts.
    pub fn play_from(&mut self, t_s: f64, state: &mut AppState) {
        self.jump(t_s, state);
        self.detached = false;
        self.playing = true;
    }

    /// How many tracks are decoded (known once the scan is over).
    pub fn known_tracks(&self) -> usize {
        self.view().map_or(0, |v| v.decoding)
    }

    /// The tracks that are decoded, a copy.
    pub fn tracks(&self) -> Vec<cw_iq::scan::TrackLine> {
        let mut tracks = self.run.as_ref().map(IqRun::tracks).unwrap_or_default();
        if self.center_hz.is_some() {
            cw_iq::scan::set_center(&mut tracks, self.center_hz);
        }
        tracks
    }

    /// The first time of the stretch that is decoded (what "Play" starts from).
    pub fn start_s(&self) -> f64 {
        self.player.as_ref().map_or(0.0, |p| p.plan().start_s())
    }

    /// The playback has handed out everything of the plan.
    pub fn player_finished(&self) -> bool {
        self.player.as_ref().is_some_and(Player::finished)
    }

    /// Goes to the time `t_s` of the file with the playback as it is (a click in the map, "to the cursor").
    pub fn jump(&mut self, t_s: f64, state: &mut AppState) {
        let t = t_s.max(0.0);
        if let Some(p) = self.player.as_mut() {
            iqplay::jump(state, p, t);
        } else {
            state.reset_playback();
        }
        self.t_s = t;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_sound_stops_at_the_frontier_of_the_decoding_and_goes_on_when_the_decoding_has_moved_on()
    {
        use super::*;
        // far from the frontier: sound at 1x, none at other speeds or in a pause
        assert!(sound_allowed(true, Speed::X1, 10.0, 60.0));
        assert!(!sound_allowed(true, Speed::X2, 10.0, 60.0));
        assert!(!sound_allowed(false, Speed::X1, 10.0, 60.0));
        // the bar stands on the frontier: the sound is paused, not played on and tuned back to the bar every second
        assert!(!sound_allowed(true, Speed::X1, 60.0, 60.0));
        assert!(!sound_allowed(true, Speed::X1, 59.9, 60.0));
        // the decoding has gone on: it plays again
        assert!(sound_allowed(true, Speed::X1, 60.0, 75.0));
        // a finished run has no frontier
        assert!(sound_allowed(true, Speed::X1, 1e6, f64::INFINITY));
        assert!(at_frontier(0.0, 0.0), "nothing decoded yet");
    }

    use super::*;

    #[test]
    fn times_are_seconds_or_minutes_and_hours() {
        assert_eq!(parse_time(""), Ok(None));
        assert_eq!(parse_time(" 90 "), Ok(Some(90.0)));
        assert_eq!(parse_time("1:30"), Ok(Some(90.0)));
        assert_eq!(parse_time("1:02:03"), Ok(Some(3723.0)));
        assert_eq!(parse_time("0:07,5"), Ok(Some(7.5)));
        assert_eq!(parse_time("x"), Err(()));
        assert_eq!(parse_time("-3"), Err(()));
        assert_eq!(parse_time("1:2:3:4"), Err(()));
        assert_eq!(parse_time("inf"), Err(()));
    }

    #[test]
    fn a_selection_fills_the_fields_and_the_band_and_clears_again() {
        let mut bar = IqBar::default();
        bar.select((30.0, 12.5), (4000.0, -2000.0));
        assert_eq!(
            (bar.from_text.as_str(), bar.to_text.as_str()),
            ("0:13", "0:30")
        );
        assert_eq!(bar.band_hz, Some((-2000.0, 4000.0)));
        assert_eq!(parse_time(&bar.from_text), Ok(Some(13.0)));
        assert_eq!(time_text(3723.4), "1:02:03");
        assert_eq!(time_text(59.5), "1:00");
        bar.clear_selection();
        assert!(bar.from_text.is_empty() && bar.to_text.is_empty() && bar.band_hz.is_none());
    }

    #[test]
    fn the_speeds_have_their_factors() {
        let f: Vec<_> = Speed::ALL.iter().map(|s| s.factor()).collect();
        assert_eq!(
            f,
            [Some(1.0), Some(2.0), Some(5.0), Some(10.0), None],
            "{f:?}"
        );
    }

    #[test]
    fn a_reversed_or_bad_stretch_is_not_started() {
        let mut bar = IqBar::default();
        let mut st = AppState::default();
        let model = cw_iq::trackdec::load_model(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(cw_iq::trackdec::DEFAULT_MODEL_DIR),
        )
        .unwrap();
        bar.from_text = "10".into();
        bar.to_text = "5".into();
        assert_eq!(
            bar.start("x.wav".into(), model.clone(), None, None, 1, &mut st),
            Err("iq_run_bad_time")
        );
        bar.from_text = "abc".into();
        assert_eq!(
            bar.start("x.wav".into(), model, None, None, 1, &mut st),
            Err("iq_run_bad_time")
        );
        assert!(bar.run.is_none());
    }

    #[test]
    fn a_run_plays_at_the_chosen_pace_and_whole_gives_all_of_it() {
        use crate::iqrun::tests::{model, scene_file};
        let p = scene_file("bar", 20.0);
        let mut bar = IqBar::default();
        let mut st = AppState::default();
        bar.start(p.clone(), model(), None, None, 2, &mut st)
            .unwrap();
        // the decoding ends (the clock of the test is real time here)
        let t0 = std::time::Instant::now();
        while bar.running() {
            assert!(t0.elapsed().as_secs() < 300);
            bar.tick(0.05, &mut st, 16);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(bar.view().unwrap().phase, RunPhase::Done);
        assert_eq!(bar.fraction(), Some(1.0));
        assert!(bar.playable_until().is_infinite());
        bar.tick(0.0, &mut st, 16);
        // real time: one second of the clock is one second of the file
        bar.play_from(0.0, &mut st);
        bar.speed = Speed::X1;
        bar.tick(4.0, &mut st, 16);
        assert!((bar.t_s - 4.0).abs() < 1e-9, "{}", bar.t_s);
        let at4: usize = st.channels.iter().map(|c| c.chars.len()).sum();
        bar.speed = Speed::X10;
        bar.tick(0.5, &mut st, 16);
        assert!((bar.t_s - 9.0).abs() < 1e-9, "{}", bar.t_s);
        let at9: usize = st.channels.iter().map(|c| c.chars.len()).sum();
        assert!(at9 > at4, "{at4} {at9}");
        // the whole of it, then the playback ends by itself
        bar.speed = Speed::Whole;
        bar.tick(0.1, &mut st, 16);
        assert!(!bar.playing, "the end was reached");
        let all: usize = st.channels.iter().map(|c| c.chars.len()).sum();
        assert!(all >= at9);
        // a jump back to 4 s gives the state of 4 s again
        bar.jump(4.0, &mut st);
        let again: usize = st.channels.iter().map(|c| c.chars.len()).sum();
        assert_eq!(again, at4);
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    /// The text of every channel as the window holds it, by the channel number.
    fn texts(st: &AppState) -> Vec<(u32, String)> {
        let mut v: Vec<(u32, String)> = st
            .channels
            .iter()
            .map(|c| {
                (
                    c.id,
                    c.chars
                        .iter()
                        .map(|ch| cw_core::token::token_str(ch.token).unwrap_or("?"))
                        .collect(),
                )
            })
            .collect();
        v.sort();
        v
    }

    /// Plays while the decoding goes on, with the context (revisions and candidates come blocks late) and at several paces: the text
    /// after the end is the text of a plan made from everything.
    fn late_revisions_reach_the_window(speed: Speed) {
        use crate::iqrun::tests::{model, scene_file};
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let settings = crate::settings::Settings {
            context: true,
            ..crate::settings::Settings::default()
        };
        let Some(cfg) = settings.context_config_plain(None, &root) else {
            eprintln!("no language model in this tree: skipped");
            return;
        };
        let p = scene_file(&format!("late-{speed:?}"), 30.0);
        let mut bar = IqBar::default();
        let mut st = AppState::default();
        bar.start(p.clone(), model(), Some(cfg), None, 2, &mut st)
            .unwrap();
        bar.speed = speed;
        bar.playing = true;
        let t0 = std::time::Instant::now();
        // the clock of the test runs faster than real time so that the playback is close behind the frontier all the time
        while bar.running() {
            assert!(t0.elapsed().as_secs() < 300);
            bar.tick(0.5, &mut st, 16);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        bar.speed = Speed::Whole;
        bar.playing = true;
        bar.tick(0.1, &mut st, 16);
        bar.tick(0.1, &mut st, 16);
        let live = texts(&st);
        // a plan made from everything, played from the start
        bar.jump(1e9, &mut st);
        let fresh = texts(&st);
        assert!(!fresh.is_empty());
        assert_eq!(live, fresh, "the text after a play during the decoding");
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn a_playback_during_the_decoding_has_the_late_revisions_at_the_slow_pace() {
        late_revisions_reach_the_window(Speed::X1);
    }

    #[test]
    fn a_playback_during_the_decoding_has_the_late_revisions_at_the_fast_pace() {
        late_revisions_reach_the_window(Speed::X10);
    }

    /// T67.50a: a typed centre frequency is in the rows and in the tracks when it has stood for a moment, not at every digit, and the text stays.
    #[test]
    fn a_typed_centre_frequency_is_taken_by_the_rows_when_it_stands() {
        use crate::iqrun::tests::{model, scene_file};
        let p = scene_file("centre", 20.0);
        let mut bar = IqBar::default();
        let mut st = AppState::default();
        // the file of the test says 7048 kHz; the field says something else
        assert!(!bar.follow_center(Some(7_048_000.0), 0.1));
        bar.start(p.clone(), model(), None, None, 2, &mut st)
            .unwrap();
        while bar.running() {
            bar.tick(0.05, &mut st, 16);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        bar.tick(1.0, &mut st, 16);
        bar.jump(1e9, &mut st);
        let rows = |st: &AppState| {
            let mut v: Vec<i64> = st
                .channels
                .iter()
                .map(|c| c.freq_hz.round() as i64)
                .collect();
            v.sort_unstable();
            v
        };
        let (was, text) = (rows(&st), texts(&st));
        assert!(!was.is_empty() && !text.is_empty());
        for digits in [7.0, 70.0, 703.0] {
            assert!(!bar.follow_center(Some(digits * 1000.0), 0.1));
            bar.tick(0.1, &mut st, 16);
        }
        assert!(bar.center_waits());
        assert_eq!(rows(&st), was, "the digits on the way move nothing");
        let typed = Some(7_030_000.0);
        assert!(!bar.follow_center(typed, 0.1));
        assert!(bar.follow_center(typed, 1.0));
        assert!(!bar.follow_center(typed, 1.0) && !bar.center_waits());
        bar.tick(0.1, &mut st, 16);
        let now: Vec<i64> = was.iter().map(|f| f - 18_000).collect();
        assert_eq!(rows(&st), now);
        assert_eq!(texts(&st), text);
        assert!(bar
            .tracks()
            .iter()
            .all(|t| (t.rf_hz.unwrap() - t.bb_hz - 7_030_000.0).abs() < 1e-6));
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn a_live_source_takes_the_window_and_the_playback_makes_it_anew() {
        use crate::iqrun::tests::{model, scene_file};
        let p = scene_file("detach", 20.0);
        let mut bar = IqBar::default();
        let mut st = AppState::default();
        bar.start(p.clone(), model(), None, None, 2, &mut st)
            .unwrap();
        while bar.running() {
            bar.tick(0.05, &mut st, 16);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        bar.speed = Speed::X1;
        bar.play_from(0.0, &mut st);
        bar.tick(6.0, &mut st, 16);
        let before = texts(&st);
        assert!(!before.is_empty());
        // the live source resets the state and starts its own channels; the playback must not add to them
        bar.detach();
        st = AppState::default();
        bar.tick(3.0, &mut st, 16);
        assert!(
            !bar.playing && st.channels.is_empty(),
            "nothing is handed to a live window"
        );
        // going on makes the window anew: the same text as before the source came
        bar.play_from(bar.t_s, &mut st);
        assert!(!bar.detached);
        assert_eq!(texts(&st).len(), before.len());
        let ids: Vec<u32> = st.channels.iter().map(|c| c.id).collect();
        let mut once = ids.clone();
        once.dedup();
        assert_eq!(ids.len(), once.len(), "no channel number twice: {ids:?}");
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }
}
