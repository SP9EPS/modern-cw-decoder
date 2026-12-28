//! The scan and decoding of an IQ file for the page, in steps (T43.5, M43): [`IqJobRun`] steps a [`cw_iq::job::IqJob`] over the bytes
//! the wide-band index holds (shared, not copied), keeps the events of the tracks in file time and plays them, as
//! [`cw_iq::play::Plan`] orders them, into a [`Session`] that has no audio of its own. The rules are those of the program
//! (`cw-app/src/iqrun.rs`, `iqbar.rs`): the same job, the same plan; the page calls [`IqJobRun::step`] from its worker until it is done.

use crate::assets::Assets;
use crate::config::WebConfig;
use crate::session::Session;
use crate::wideindex::{SharedReader, WideIndex};
use cw_iq::decode::{TrackEvent, TracksDecoded};
use cw_iq::job::{IqJob, JobOptions, JobStep};
use cw_iq::play::{Plan, Player};
use cw_iq::progress::Phase;
use cw_iq::scan::TrackLine;
use serde_json::json;
use std::sync::Arc;

/// Seconds the playback stays behind the decoder's frontier (as `cw-app`'s `FRONTIER_MARGIN_S`).
pub const FRONTIER_MARGIN_S: f64 = 3.0;

/// A job over the bytes of the page's index.
pub struct IqJobRun {
    job: Option<IqJob<SharedReader>>,
    events: Vec<TrackEvent>,
    tracks: Vec<TrackLine>,
    result: Option<TracksDecoded>,
    phase: &'static str,
    progress: (u64, u64),
    frontier_s: f64,
    error: String,
    player: Option<Player>,
    planned: (usize, f64),
    stale: bool,
    /// The centre frequency to use instead of the file's (the typed one), and whether the plan does not have it yet.
    center: Option<Option<f64>>,
    moved: bool,
}

impl IqJobRun {
    /// Starts a job on the file of `index` (which must be complete) for the stretch `from_s`..`to_s` (seconds from the first frame, `NaN`
    /// = unlimited) and the sub-band `band` (baseband Hz, `None` = all). The model comes from `assets` as for a session; the
    /// context of the configuration is ignored (the page decodes an IQ file without context).
    pub fn new(
        index: &WideIndex,
        assets: &Assets,
        _config: &WebConfig,
        from_s: f64,
        to_s: f64,
        band: Option<(f64, f64)>,
    ) -> Result<Self, String> {
        let (reader, stats) = index.job_inputs()?;
        let model = Arc::new(assets.model().map_err(|e| e.to_string())?);
        let opts = JobOptions {
            from_s: from_s.is_finite().then_some(from_s),
            to_s: to_s.is_finite().then_some(to_s),
            band_hz: band,
            jobs: 1,
            // no context on the page for an IQ file (decision 7 of M43; `docs/web.md`): the configuration's context is not used here
            context: None,
            keep_events: true,
            ..JobOptions::default()
        };
        let job = IqJob::new(reader, stats, model, opts).map_err(|e| e.to_string())?;
        Ok(IqJobRun {
            job: Some(job),
            events: Vec::new(),
            tracks: Vec::new(),
            result: None,
            phase: "scan",
            progress: (0, 0),
            frontier_s: 0.0,
            error: String::new(),
            player: None,
            planned: (0, f64::NEG_INFINITY),
            stale: false,
            center: None,
            moved: false,
        })
    }

    /// Works on about `max_frames` frames; the state as JSON: `phase` (`scan`, `decode`, `done`, `failed`), `done`, `total`
    /// (frames of the pass), `frontier_s` (seconds up to which the events are final), `decoding` (tracks), `decoded` (of them, up to the frontier), `events`, `error`.
    pub fn step(&mut self, max_frames: u64) -> String {
        if let Some(job) = self.job.as_mut() {
            match job.step(max_frames) {
                Ok(JobStep::More(p)) => {
                    self.phase = if p.phase == Phase::Spectrum {
                        "scan"
                    } else {
                        "decode"
                    };
                    self.progress = (p.done, p.total);
                }
                Ok(JobStep::Done) => self.phase = "finishing",
                Err(e) => {
                    self.error = e.to_string();
                    self.phase = "failed";
                    self.job = None;
                }
            }
        }
        if let Some(job) = self.job.as_mut() {
            self.events.extend(job.take_events());
            self.frontier_s = job.decode_frontier_s();
            if self.tracks.is_empty() {
                self.tracks = job.decoding_tracks().to_vec();
                self.name_tracks();
            }
        }
        if self.phase == "finishing" {
            if let Some(mut job) = self.job.take() {
                self.events.extend(job.take_events());
                let out = job.finish();
                self.result = Some(out);
            }
            self.phase = "done";
            self.frontier_s = f64::INFINITY;
        }
        self.state_json()
    }

    /// Stops the job: what was decoded stays (the tracks that were not finished have no transmissions).
    pub fn abort(&mut self) {
        if let Some(mut job) = self.job.take() {
            self.events.extend(job.take_events());
            let unjudged = cw_iq::play::unjudged_rest(&self.events);
            self.events.extend(unjudged);
            let tracks = job.decoding_tracks().to_vec();
            if !tracks.is_empty() {
                self.tracks = tracks;
                self.name_tracks();
            }
            self.result = Some(job.finish());
        }
        if self.phase != "failed" {
            self.phase = "done";
            self.frontier_s = f64::INFINITY;
        }
    }

    fn name_tracks(&mut self) {
        if let Some(center) = self.center {
            cw_iq::scan::set_center(&mut self.tracks, center);
        }
    }

    /// The centre frequency of the band, Hz (`None`: not known), typed for a file that does not say it: the tracks and the next plan have the radio
    /// frequencies of it, also for what was played already ([`IqJobRun::take_stale`]).
    pub fn set_center(&mut self, center_hz: Option<f64>) {
        if self.center == Some(center_hz) {
            return;
        }
        self.center = Some(center_hz);
        self.name_tracks();
        self.moved = true;
    }

    /// The state of the job as JSON (see [`IqJobRun::step`]).
    pub fn state_json(&self) -> String {
        json!({
            "phase": self.phase, "done": self.progress.0, "total": self.progress.1,
            "frontier_s": if self.frontier_s.is_finite() { json!(self.frontier_s) } else { json!(null) },
            "decoding": self.tracks.len(), "events": self.events.len(), "error": self.error,
            "decoded": cw_iq::job::tracks_done(&self.tracks, self.frontier_s),
        })
        .to_string()
    }

    /// The tracks that are decoded (known once the scan is over) as JSON lines: what `iq scan` writes for them.
    pub fn tracks_json(&self) -> String {
        serde_json::to_string(&self.tracks).unwrap_or_else(|_| "[]".to_string())
    }

    /// The time, seconds, up to which the playback may go now.
    pub fn playable_until(&self) -> f64 {
        match self.phase {
            "decode" => (self.frontier_s - FRONTIER_MARGIN_S).max(0.0),
            "done" => f64::INFINITY,
            _ => 0.0,
        }
    }

    /// Makes the plan from the events that are final (up to [`IqJobRun::playable_until`]) for at most `max_channels` channels at a
    /// time, when there are more than the last plan had; the new player is moved to where the old one was, handing nothing out (but see
    /// [`IqJobRun::take_stale`]).
    /// `true` when a plan was made.
    pub fn replan(&mut self, max_channels: usize) -> bool {
        let until = self.playable_until();
        if ((self.events.len(), until) == self.planned && !self.moved)
            || (until <= 0.0 && self.phase != "done")
        {
            return false;
        }
        let events: Vec<TrackEvent> = self
            .events
            .iter()
            .filter(|e| cw_iq::decode::event_time(&e.event) <= until)
            .cloned()
            .collect();
        let tx = self.result.as_ref().map(|r| r.tx.as_slice()).unwrap_or(&[]);
        let plan = Plan::build(&events, &self.tracks, tx, max_channels);
        match self.player.as_mut() {
            Some(p) => {
                if p.replace_plan(plan) || self.moved {
                    self.stale = true;
                }
            }
            None => self.player = Some(Player::new(plan)),
        }
        self.planned = (self.events.len(), until);
        self.moved = false;
        true
    }

    /// Whether the last [`IqJobRun::replan`] gave events before the time the playback was at (a revision that came late): the page
    /// then makes the session anew and plays the plan again up to that time. Reading it clears it.
    pub fn take_stale(&mut self) -> bool {
        std::mem::take(&mut self.stale)
    }

    /// The first and the last time of the plan, seconds (`None` before a plan).
    pub fn plan_span(&self) -> Option<(f64, f64)> {
        self.player
            .as_ref()
            .map(|p| (p.plan().start_s(), p.plan().end_s()))
    }

    /// Hands the events of the plan up to `t_s` to `session` (as the engine's events) and returns what the session says, JSON.
    pub fn play_into(&mut self, session: &mut Session, t_s: f64) -> String {
        let Some(p) = self.player.as_mut() else {
            return "[]".to_string();
        };
        let mut batch = Vec::new();
        p.advance_to(t_s, |e| batch.push(e.clone()));
        session.push_events(batch, t_s)
    }

    /// Back to the start of the plan (the page makes a new session for it).
    pub fn rewind(&mut self) {
        if let Some(p) = self.player.as_mut() {
            p.rewind();
        }
    }

    /// Whether the plan has been handed out completely.
    pub fn finished(&self) -> bool {
        self.player.as_ref().is_some_and(Player::finished)
    }
}
