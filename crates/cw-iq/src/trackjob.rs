//! The decoding of the tracks of a live band, apart from the band itself (T44.30).
//!
//! [`crate::live::LiveBand`] first decides what happens to its tracks (a [`Plan`]) and decodes them afterwards. The decisions come
//! from the spectrum only, never from what was decoded, and every track has a decoder of its own, so the jobs of a plan can run in
//! any order and on any thread. The plan remembers the place of the events of every job, so the band reports them in one order,
//! whoever did the work.

use crate::decode::{Ctx, Work};
use crate::error::IqError;
use crate::history::{Frames, BLOCK};
use crate::live::{CloseReason, LiveBand, LiveEvent};
use crate::rttyband::{RttyBand, RttyTrack};
use crate::spectrum::RowBuffers;
use crate::trackdec::{AfcRange, TrackContext};
use cw_decode::Model;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Buffers that a thread keeps while it works for one band after another; nothing is remembered in them.
#[derive(Default)]
pub(crate) struct Tools {
    pub(crate) row: RowBuffers,
    pub(crate) audio: Vec<f32>,
}

/// What the decoders of all tracks of a band have in common.
pub(crate) struct Common {
    pub(crate) model: Option<Arc<Model>>,
    pub(crate) sample_rate: u32,
    pub(crate) center_hz: Option<f64>,
    pub(crate) context: Option<Arc<TrackContext>>,
    /// Frames of a segment of a track, whole blocks ([`crate::live::LiveConfig::segment_s`]).
    pub(crate) segment: u64,
    /// How far the AFC of a decoder may go from the tone of its station.
    pub(crate) afc: AfcRange,
}

impl Common {
    /// The end of the segment that begins at `f0`: an aligned frame number, `segment` frames (whole blocks) after its start.
    pub(crate) fn segment_end(&self, f0: u64) -> u64 {
        (f0 + self.segment) / BLOCK * BLOCK
    }

    fn ctx(&self, gain: f64, at: u64) -> Result<Ctx<'_>, IqError> {
        Ok(Ctx {
            model: self
                .model
                .as_ref()
                .ok_or_else(|| IqError::Invalid("CW track requires a CW model".into()))?,
            sample_rate: self.sample_rate,
            gain,
            center_hz: self.center_hz,
            start_unix: None,
            duration_s: at as f64 / f64::from(self.sample_rate),
            context: self.context.as_deref(),
            nbest: false,
            keep_events: true,
            afc: self.afc,
        })
    }
}

/// A track that is decoded now.
pub(crate) struct Active {
    pub(crate) work: Work,
    /// First frame not yet fed.
    pub(crate) fed: u64,
    pub(crate) snr: f64,
    /// Fixed when the track was opened.
    pub(crate) gain: f64,
    /// What is reported before the events the decoder still keeps.
    pub(crate) events: Vec<LiveEvent>,
}

/// The end of a track.
pub(crate) struct End {
    pub(crate) reason: CloseReason,
    /// The track is decoded up to this frame.
    pub(crate) f1: u64,
    /// Frames of the stream at the moment of the decision.
    pub(crate) at: u64,
}

/// The work of one track in one step: the new frames, the end of the track, or both in this order.
pub(crate) struct TrackJob {
    /// The track; it is gone after the job when it ended (or failed).
    a: Option<Box<Active>>,
    common: Arc<Common>,
    frames: Frames,
    /// The track is fed up to this frame.
    feed: Option<u64>,
    /// Frames of the stream received so far.
    total: u64,
    end: Option<End>,
    fed: Vec<LiveEvent>,
    ended: Vec<LiveEvent>,
    failed: Option<IqError>,
}

impl TrackJob {
    /// A job for `a` with the frames it needs.
    pub(crate) fn new(
        a: Box<Active>,
        common: Arc<Common>,
        frames: Frames,
        total: u64,
        feed: Option<u64>,
        end: Option<End>,
    ) -> TrackJob {
        TrackJob {
            a: Some(a),
            common,
            frames,
            feed,
            total,
            end,
            fed: Vec::new(),
            ended: Vec::new(),
            failed: None,
        }
    }

    /// Frames to be decoded: the longest job is best begun first.
    pub(crate) fn size(&self) -> u64 {
        let to = self.end.as_ref().map(|e| e.f1).max(self.feed);
        let from = self.a.as_ref().map_or(0, |a| a.fed);
        to.map_or(0, |t| t.saturating_sub(from))
    }

    /// Does the work; `audio` is a buffer to use.
    pub(crate) fn run(&mut self, audio: &mut Vec<f32>) {
        let Some(mut a) = self.a.take() else {
            return;
        };
        match self.decode(&mut a, audio) {
            Ok(()) if self.end.is_none() => self.a = Some(a),
            Ok(()) => {}
            Err(e) => self.failed = Some(e),
        }
        self.frames = Frames::default();
    }

    fn decode(&mut self, a: &mut Active, audio: &mut Vec<f32>) -> Result<(), IqError> {
        if let Some(to) = self.feed {
            loop {
                let end = self.common.segment_end(a.work.f0);
                if to < end {
                    break;
                }
                let e = End {
                    reason: CloseReason::Segment,
                    f1: end,
                    at: end,
                };
                a.end(&self.common, &self.frames, &e, audio, &mut self.fed)?;
                // a station that moved is no longer where its track was opened (T70.6)
                a.moved(&self.common.ctx(a.gain, end)?, end);
                a.work.move_to(end);
                let moves = std::mem::take(&mut a.work.moves);
                a.work = Work::live(a.work.id, a.work.tone, a.snr, end);
                a.work.moves = moves;
                a.fed = end;
            }
            let ctx = self.common.ctx(a.gain, self.total)?;
            a.feed(&ctx, &self.frames, to, audio)?;
            a.report(&mut self.fed);
        }
        if let Some(e) = &self.end {
            a.end(&self.common, &self.frames, e, audio, &mut self.ended)?;
        }
        Ok(())
    }
}

impl Active {
    /// Feeds the frames up to `to` into the decoder, in pieces cut on absolute frame numbers: what a decoder gets does not depend
    /// on the cut of the input.
    fn feed(
        &mut self,
        ctx: &Ctx<'_>,
        frames: &Frames,
        to: u64,
        audio: &mut Vec<f32>,
    ) -> Result<(), IqError> {
        // starved: the history no longer holds it (cannot happen within the configured history)
        self.fed = self.fed.max(frames.start());
        while self.fed < to {
            let end = ((self.fed / BLOCK + 1) * BLOCK).min(to);
            let piece = frames.get(self.fed, end).ok_or_else(|| {
                IqError::Invalid(format!("frames {}..{end} are not on record", self.fed))
            })?;
            self.moved(ctx, self.fed);
            self.work.advance(ctx, self.fed, piece, audio)?;
            self.fed = end;
        }
        Ok(())
    }

    /// Ends the track: feeds it up to the end of its window, finishes the decoder and reports.
    fn end(
        &mut self,
        common: &Common,
        frames: &Frames,
        e: &End,
        audio: &mut Vec<f32>,
        out: &mut Vec<LiveEvent>,
    ) -> Result<(), IqError> {
        self.work.f1 = e.f1;
        // a track that is taken away in the middle of a transmission: many may end in one step, so none of them waits for a second
        // opinion about a part of a text. The last frames that are fed finish the decoder, so it is said before.
        self.work.cut = !matches!(e.reason, CloseReason::Ended | CloseReason::Finish);
        let ctx = common.ctx(self.gain, e.at)?;
        self.feed(&ctx, frames, e.f1, audio)?;
        if self.work.done.is_none() {
            self.work.finish(&ctx, audio);
        }
        self.report(out);
        out.push(LiveEvent::Closed {
            track: self.work.id,
            reason: e.reason,
            tx: self.work.done.take().unwrap_or_default(),
        });
        Ok(())
    }

    /// Notes the new tone that the decoder takes at frame `at`, after what it has said so far: so the order of the events does not
    /// depend on the cut of the input.
    fn moved(&mut self, ctx: &Ctx<'_>, at: u64) {
        let Some(&(frame, bb_hz)) = self.work.moves.iter().take_while(|m| m.0 <= at).last() else {
            return;
        };
        self.events
            .extend(self.work.pending.drain(..).map(LiveEvent::Engine));
        self.events.push(LiveEvent::Moved {
            track: self.work.id,
            at_s: frame as f64 / f64::from(ctx.sample_rate),
            bb_hz,
            rf_hz: ctx.center_hz.map(|c| c + bb_hz),
        });
    }

    /// Hands over the events of the decoder.
    fn report(&mut self, out: &mut Vec<LiveEvent>) {
        out.append(&mut self.events);
        out.extend(self.work.pending.drain(..).map(LiveEvent::Engine));
    }
}

/// Independent decoder work for a CW track or an RTTY pair.
pub(crate) enum Job {
    Cw(TrackJob),
    Rtty(RttyJob),
}

impl Job {
    pub(crate) fn size(&self) -> u64 {
        match self {
            Self::Cw(job) => job.size(),
            Self::Rtty(job) => job.to.saturating_sub(job.track.fed),
        }
    }

    pub(crate) fn run(&mut self, audio: &mut Vec<f32>) {
        match self {
            Self::Cw(job) => job.run(audio),
            Self::Rtty(job) => job.run(audio),
        }
    }
}

pub(crate) struct RttyJob {
    track: Box<RttyTrack>,
    frames: Frames,
    fs: f64,
    to: u64,
    events: Vec<LiveEvent>,
}

impl RttyJob {
    fn run(&mut self, audio: &mut Vec<f32>) {
        self.track.fed = self.track.fed.max(self.frames.start());
        while self.track.fed < self.to {
            let from = self.track.fed;
            let end = ((from / BLOCK + 1) * BLOCK).min(self.to);
            let Some(frames) = self.frames.get(from, end) else {
                break;
            };
            let step = self.track.feed(from, frames, self.fs, audio);
            LiveBand::rtty_events(self.track.id, step, &mut self.events);
        }
        self.frames = Frames::default();
    }
}

/// One place in the order of the events of a step.
enum Piece {
    Event(LiveEvent),
    /// What job number `.0` reports while the track is fed.
    Fed(usize),
    /// What job number `.0` reports at the end of the track.
    Ended(usize),
    /// Kept for a track that turned out to have nothing to do or not to be opened.
    Nothing,
}

/// What a band has decided in a step, before anything is decoded.
#[derive(Default)]
pub(crate) struct Plan {
    /// The work. All of it must have run before the plan goes back to the band.
    pub(crate) jobs: Vec<Job>,
    order: Vec<Piece>,
    /// Tracks to be fed that have no job yet: `track -> (up to this frame, place in the order)`.
    feeds: BTreeMap<u32, (u64, usize)>,
    /// The first thing that went wrong while the plan was made.
    pub(crate) failed: Option<IqError>,
    /// A track that loses its decoder in the step that gave it one is not opened ([`Plan::of_a_fixed_step`]).
    lasting_only: bool,
    /// The tracks opened in this plan that may still be taken back: `track -> (place of `Opened`, what is reported instead)`.
    fresh: BTreeMap<u32, (usize, Option<LiveEvent>)>,
}

impl Plan {
    /// A plan that leaves out the tracks that get a decoder and lose it to a stronger one within the same step (T44.31): they would
    /// decode the seconds before their first hit only to be closed. For a caller whose steps have a fixed length: otherwise what
    /// is left out would depend on how the input is cut.
    pub(crate) fn of_a_fixed_step() -> Plan {
        Plan {
            lasting_only: true,
            ..Plan::default()
        }
    }

    /// The next event in the order.
    pub(crate) fn event(&mut self, e: LiveEvent) {
        self.order.push(Piece::Event(e));
    }

    /// The next event in the order is that `track` is opened; `instead` is reported when the opening is taken back.
    pub(crate) fn opened(&mut self, track: u32, e: LiveEvent, instead: Option<LiveEvent>) {
        if self.lasting_only {
            self.fresh.insert(track, (self.order.len(), instead));
        }
        self.event(e);
    }

    /// Takes back the opening of `track`, which a stronger one replaces. `false` when the track was not opened in this plan or
    /// when openings are not taken back: its end is then reported as usual.
    pub(crate) fn take_back(&mut self, track: u32) -> bool {
        let Some((place, instead)) = self.fresh.remove(&track) else {
            return false;
        };
        if let Some(p) = self.order.get_mut(place) {
            *p = instead.map_or(Piece::Nothing, Piece::Event);
        }
        self.feeds.remove(&track);
        true
    }

    /// The next events in the order come from feeding `track` up to frame `to`. The job is made later ([`Plan::take_feeds`]): the
    /// track may still end in this step, after it was fed.
    pub(crate) fn feed(&mut self, track: u32, to: u64) {
        self.feeds.insert(track, (to, self.order.len()));
        self.order.push(Piece::Nothing);
    }

    /// Takes the feeding of `track`, when one is planned, to put it into a job: `(up to this frame, place)`.
    pub(crate) fn take_feed(&mut self, track: u32) -> Option<(u64, usize)> {
        self.feeds.remove(&track)
    }

    /// Takes all the feeding that is planned and has no job yet, by track number.
    pub(crate) fn take_feeds(&mut self) -> BTreeMap<u32, (u64, usize)> {
        std::mem::take(&mut self.feeds)
    }

    /// Adds a job; `place` is the place of the events of its feeding, those of its end come next in the order.
    pub(crate) fn job(&mut self, job: TrackJob, place: Option<usize>) {
        let k = self.jobs.len();
        if let Some(p) = place.and_then(|p| self.order.get_mut(p)) {
            *p = Piece::Fed(k);
        }
        if job.end.is_some() {
            self.order.push(Piece::Ended(k));
        }
        self.jobs.push(Job::Cw(job));
    }

    pub(crate) fn rtty_job(&mut self, track: RttyTrack, frames: Frames, fs: f64, to: u64) {
        self.order.push(Piece::Fed(self.jobs.len()));
        self.jobs.push(Job::Rtty(RttyJob {
            track: Box::new(track),
            frames,
            fs,
            to,
            events: Vec::new(),
        }));
    }

    /// Appends the events in their order to `out` and puts the tracks that go on back into `active`. Gives the first error.
    pub(crate) fn finish(
        self,
        out: &mut Vec<LiveEvent>,
        active: &mut BTreeMap<u32, Box<Active>>,
        mut rtty: Option<&mut RttyBand>,
    ) -> Result<(), IqError> {
        let Plan {
            mut jobs,
            order,
            mut failed,
            ..
        } = self;
        for p in order {
            match p {
                Piece::Event(e) => out.push(e),
                Piece::Fed(k) => match jobs.get_mut(k) {
                    Some(Job::Cw(j)) => out.append(&mut j.fed),
                    Some(Job::Rtty(j)) => out.append(&mut j.events),
                    None => {}
                },
                Piece::Ended(k) => {
                    if let Some(Job::Cw(j)) = jobs.get_mut(k) {
                        out.append(&mut j.ended);
                    }
                }
                Piece::Nothing => {}
            }
        }
        for job in jobs {
            match job {
                Job::Cw(j) => {
                    active.extend(j.a.map(|a| (a.work.id, a)));
                    failed = failed.or(j.failed);
                }
                Job::Rtty(j) => {
                    if let Some(band) = rtty.as_deref_mut() {
                        band.tracks.insert(j.track.id, *j.track);
                    }
                }
            }
        }
        failed.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::History;
    use crate::trackdec::load_model;
    use std::path::Path;

    fn common() -> Arc<Common> {
        Arc::new(Common {
            model: Some(load_model(Path::new("../../models/cw-v1-s-v7")).unwrap()),
            sample_rate: 48_000,
            center_hz: None,
            context: None,
            segment: 3 * BLOCK,
            afc: AfcRange::default(),
        })
    }

    fn active(id: u32, f0: u64) -> Box<Active> {
        Box::new(Active {
            work: Work::live(id, 1000.0, 20.0, f0),
            fed: f0,
            snr: 20.0,
            gain: 1.0,
            events: Vec::new(),
        })
    }

    /// Track number and reason of the ends; a skipped track stands for "event".
    fn ends(ev: &[LiveEvent]) -> Vec<(u32, Option<CloseReason>)> {
        ev.iter()
            .filter_map(|e| match e {
                LiveEvent::Closed { track, reason, .. } => Some((*track, Some(*reason))),
                LiveEvent::Skipped { track, .. } => Some((*track, None)),
                _ => None,
            })
            .collect()
    }

    fn skipped(track: u32) -> LiveEvent {
        LiveEvent::Skipped {
            track,
            bb_hz: 0.0,
            snr_db: 0.0,
        }
    }

    /// The events come in the order of the plan, whatever the order in which the jobs were made and run.
    #[test]
    fn the_events_keep_the_places_of_the_plan() {
        let common = common();
        let mut h = History::new(0);
        h.push(&vec![(0.01, 0.0); 8 * BLOCK as usize], 1 << 30, 0);
        let total = h.end();
        let job = |id: u32, feed: Option<u64>, end: Option<CloseReason>| {
            let end = end.map(|reason| End {
                reason,
                f1: total,
                at: total,
            });
            TrackJob::new(active(id, 0), common.clone(), h.since(0), total, feed, end)
        };
        let mut plan = Plan::default();
        plan.event(skipped(100));
        plan.job(job(7, None, Some(CloseReason::Ended)), None);
        plan.feed(1, total);
        plan.feed(2, total);
        plan.feed(3, total);
        plan.event(skipped(101));
        // track 2 ends after it was fed, track 3 has nothing to do
        let (to, place) = plan.take_feed(2).unwrap();
        plan.job(job(2, Some(to), Some(CloseReason::Shed)), Some(place));
        plan.event(skipped(102));
        let mut feeds = plan.take_feeds();
        assert_eq!(feeds.len(), 2);
        feeds.remove(&3);
        for (id, (to, place)) in feeds {
            plan.job(job(id, Some(to), None), Some(place));
        }
        let mut audio = Vec::new();
        for j in plan.jobs.iter_mut().rev() {
            j.run(&mut audio);
        }
        let mut out = Vec::new();
        let mut on = BTreeMap::new();
        plan.finish(&mut out, &mut on, None).unwrap();
        assert_eq!(on.keys().copied().collect::<Vec<_>>(), [1]);
        assert_eq!((on[&1].fed, on[&1].work.f0), (total, 6 * BLOCK));
        let seg = Some(CloseReason::Segment);
        assert_eq!(
            ends(&out),
            [
                (100, None),
                (7, Some(CloseReason::Ended)),
                (1, seg),
                (1, seg),
                (2, seg),
                (2, seg),
                (101, None),
                (2, Some(CloseReason::Shed)),
                (102, None),
            ]
        );
    }

    /// T44.31: an opening that is taken back leaves nothing behind but what is reported instead; only the plan of a fixed step
    /// takes openings back, and only its own ones.
    #[test]
    fn an_opening_is_taken_back_without_a_trace() {
        let opened = |track| LiveEvent::Opened {
            track,
            bb_hz: 0.0,
            rf_hz: None,
            t_first: 0.0,
            snr_db: 0.0,
        };
        let mut plan = Plan::of_a_fixed_step();
        plan.opened(1, opened(1), Some(skipped(1)));
        plan.opened(2, opened(2), None);
        plan.opened(3, opened(3), Some(skipped(3)));
        plan.feed(1, 100);
        plan.feed(3, 100);
        assert!(plan.take_back(1) && plan.take_back(2));
        assert!(!plan.take_back(1), "it is taken back already");
        assert!(!plan.take_back(4), "it was opened before this plan");
        // opened once more in the same step, now for good
        plan.opened(2, opened(2), None);
        assert_eq!(plan.take_feeds().into_keys().collect::<Vec<_>>(), [3]);
        let list = |plan: Plan| {
            let mut out = Vec::new();
            plan.finish(&mut out, &mut BTreeMap::new(), None).unwrap();
            out.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>()
        };
        let want = [skipped(1), opened(3), opened(2)].map(|e| format!("{e:?}"));
        assert_eq!(list(plan), want);

        let mut plan = Plan::default();
        plan.opened(1, opened(1), Some(skipped(1)));
        assert!(!plan.take_back(1));
        assert_eq!(list(plan), [format!("{:?}", opened(1))]);
    }

    /// Frames that are not on record are an error of the job (the track is given up), not a silent hole in what is decoded.
    #[test]
    fn missing_frames_are_reported() {
        let mut h = History::new(0);
        for _ in 0..8 {
            let needed = h.end();
            h.push(&vec![(0.01, 0.0); BLOCK as usize], 1 << 30, needed);
        }
        let mut plan = Plan::default();
        plan.feed(1, h.end());
        let (to, place) = plan.take_feed(1).unwrap();
        let job = TrackJob::new(active(1, 0), common(), h.since(0), h.end(), Some(to), None);
        plan.job(job, Some(place));
        plan.jobs[0].run(&mut Vec::new());
        let mut out = Vec::new();
        let mut on = BTreeMap::new();
        let res = plan.finish(&mut out, &mut on, None);
        assert!(on.is_empty() && out.is_empty());
        assert!(res.unwrap_err().to_string().contains("not on record"));
    }

    /// A station that still sends when its track is taken away: what the network wrote stays.
    #[test]
    fn a_track_that_is_taken_away_is_not_read_again() {
        use crate::trackdec::second_tests::{context, root, station};
        use cw_engine::EngineEvent;
        // the tiny network is sure of nothing
        let common = Common {
            model: Some(load_model(&root("testdata/model-tiny")).unwrap()),
            sample_rate: 48_000,
            center_hz: None,
            context: Some(Arc::new(context())),
            segment: 1000 * BLOCK,
            afc: AfcRange::default(),
        };
        let mut h = History::new(0);
        h.push(&station(48_000, 1000.0, 13.0), 1 << 30, 0);
        let total = h.end();
        let again = |reason: CloseReason, fed_to: u64| {
            let (mut out, mut audio) = (Vec::new(), Vec::new());
            let mut a = active(1, 0);
            let ctx = common.ctx(1.0, total).unwrap();
            a.feed(&ctx, &h.since(0), fed_to, &mut audio).unwrap();
            let e = End {
                reason,
                f1: total,
                at: total,
            };
            a.end(&common, &h.since(0), &e, &mut audio, &mut out)
                .unwrap();
            let second = |e: &&LiveEvent| {
                let LiveEvent::Engine(t) = e else {
                    return false;
                };
                matches!(t.event, EngineEvent::Revision { second: true, .. })
            };
            out.iter().filter(second).count()
        };
        // fed to the last whole block, as a band does it, and to the very end
        for fed_to in [total / BLOCK * BLOCK, total] {
            assert!(again(CloseReason::Ended, fed_to) > 0, "{fed_to}");
            for reason in [CloseReason::Shed, CloseReason::Gap, CloseReason::Segment] {
                assert_eq!(again(reason, fed_to), 0, "{reason:?} {fed_to}");
            }
        }
    }
}
