//! One step of several [`LiveBand`]s on several threads, with one ranking of their tracks (T44.30, FUNC1.2).
//!
//! Used by the skimmer of a whole band (`cw_iq::skimmer`, a feature of this crate) and by `cw-skim`, which runs independent
//! streams. A step has a fixed length: every band gets the number of decoders it may use (tracks above it are ended, the weakest
//! first), looks at its new frames and the tracks of all bands are then decoded, **every track on its own**, the longest first.
//! A track that would get a decoder and lose it to a stronger one within the same step is not opened at all (T44.31). The events
//! are in the order of the bands and, inside a band, in the order of its own decisions, whatever the number of threads.
//!
//! [`rank_bands`] is the shared answer to "who keeps a decoder": the budget goes to the strongest tracks of all bands.

use crate::error::IqError;
use crate::live::{Frame, LiveBand, LiveEvent};
use crate::trackjob::{Plan, Tools, TrackJob};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// A decoded track keeps its place against a newcomer that is not stronger by this much (dB), like [`crate::live::SHED_MARGIN_DB`].
pub const KEEP_MARGIN_DB: f64 = crate::live::SHED_MARGIN_DB;

/// Orders the tracks of several bands for the budget: the strongest first, a decoded track counting [`KEEP_MARGIN_DB`] more;
/// equal scores by band and track number. The input is `(band, track number, SNR in dB, decoded now)` (the last three as
/// [`LiveBand::track_snrs`] gives them), the output the band of every track in this order; the first `budget` of them get a
/// decoder.
pub fn rank_bands(tracks: impl IntoIterator<Item = (usize, u32, f64, bool)>) -> Vec<usize> {
    let mut all: Vec<(f64, usize, u32)> = tracks
        .into_iter()
        .map(|(k, id, snr, active)| {
            let score = if active { snr + KEEP_MARGIN_DB } else { snr };
            (score, k, id)
        })
        .collect();
    all.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    all.into_iter().map(|t| t.1).collect()
}

/// Gives `band` `max_tracks` decoders: a plan of a step of fixed length that already ends the tracks above that number.
pub(crate) fn shed_plan(band: &mut LiveBand, max_tracks: usize) -> Plan {
    let mut plan = Plan::of_a_fixed_step();
    band.set_max_tracks(max_tracks);
    band.plan_shed(max_tracks, &mut plan);
    plan
}

/// One band of a step: the frames to look at and the number of decoders it may use.
pub struct BandStep<'a> {
    /// The band.
    pub band: &'a mut LiveBand,
    /// The new frames of the band (may be empty: then only the tracks above `max_tracks` are ended).
    pub frames: &'a [Frame],
    /// Most tracks decoded at once in this band.
    pub max_tracks: usize,
}

/// Threads that decode the tracks of several bands. It remembers nothing about the bands (only buffers).
pub struct BandPool {
    /// One set for every thread.
    tools: Vec<Tools>,
}

impl BandPool {
    /// A pool of `workers` threads beside the calling one, which takes part too; 0 = the calling thread alone.
    pub fn new(workers: usize) -> BandPool {
        BandPool {
            tools: (0..=workers).map(|_| Tools::default()).collect(),
        }
    }

    /// Advances every band by one step: applies its `max_tracks` (the weakest tracks above it end with
    /// [`crate::live::CloseReason::Shed`]), feeds its frames and decodes the tracks of all bands on the threads of the pool.
    /// Appends `(index in `bands`, event)` to `out`, band after band; gives the first error in this order (every band is
    /// finished all the same). The result does not depend on the number of threads.
    pub fn step(
        &mut self,
        bands: Vec<BandStep<'_>>,
        out: &mut Vec<(usize, LiveEvent)>,
    ) -> Result<(), IqError> {
        let slots = bands.into_iter().map(|b| {
            let plan = shed_plan(b.band, b.max_tracks);
            Slot {
                band: b.band,
                frames: b.frames,
                plan,
            }
        });
        let step = Step::new(slots, LiveBand::plan_push);
        step.run(&mut self.tools, || (), |k, e| out.push((k, e)))
    }

    /// Ends the streams of the bands (as [`LiveBand::finish`] does) with the threads of the pool; events as in
    /// [`BandPool::step`].
    pub fn finish(
        &mut self,
        bands: Vec<&mut LiveBand>,
        out: &mut Vec<(usize, LiveEvent)>,
    ) -> Result<(), IqError> {
        let slots = bands.into_iter().map(|band| Slot {
            band,
            frames: &[],
            plan: Plan::default(),
        });
        let end = Step::new(slots, |band, _, _, plan| band.plan_finish(plan));
        end.run(&mut self.tools, || (), |k, e| out.push((k, e)))
    }
}

/// One band of a step: the band, the frames to look at, what the band has decided.
pub(crate) struct Slot<'a> {
    pub(crate) band: &'a mut LiveBand,
    pub(crate) frames: &'a [Frame],
    pub(crate) plan: Plan,
}

/// Work of one track that waits for a thread. The greatest is the longest (it is begun first: the step ends when the last job
/// ends); the rest of the order only makes it a total one.
struct Waiting {
    size: u64,
    band: usize,
    index: usize,
    job: TrackJob,
}

impl Waiting {
    fn key(&self) -> (u64, Reverse<usize>, Reverse<usize>) {
        (self.size, Reverse(self.band), Reverse(self.index))
    }
}

impl Ord for Waiting {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(&other.key())
    }
}

impl PartialOrd for Waiting {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Waiting {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for Waiting {}

#[derive(Default)]
struct Queue {
    /// Bands given to a thread so far.
    given: usize,
    /// Bands a thread is looking at now: they may still bring jobs.
    open: usize,
    jobs: BinaryHeap<Waiting>,
    done: Vec<(usize, usize, TrackJob)>,
}

enum Task {
    Band(usize),
    Track(Waiting),
}

/// The work of one step, shared by its threads: first every band is looked at, which brings the jobs of its tracks, then the
/// jobs are done, the longest first.
pub(crate) struct Step<'a, F> {
    slots: Vec<Mutex<Slot<'a>>>,
    queue: Mutex<Queue>,
    more: Condvar,
    look: F,
}

/// The lock of a mutex; a thread that panicked does not matter here (the step panics as a whole when its threads are joined).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A band a thread is looking at. Its jobs are handed over when this is dropped, so also after a panic: nobody waits for ever.
struct Looking<'s, 'a, F> {
    step: &'s Step<'a, F>,
    jobs: Vec<Waiting>,
}

impl<F> Drop for Looking<'_, '_, F> {
    fn drop(&mut self) {
        let mut q = lock(&self.step.queue);
        q.open -= 1;
        q.jobs.extend(self.jobs.drain(..));
        drop(q);
        self.step.more.notify_all();
    }
}

impl<'a, F> Step<'a, F>
where
    F: Fn(&mut LiveBand, &[Frame], &mut Tools, &mut Plan) + Sync,
{
    pub(crate) fn new(slots: impl Iterator<Item = Slot<'a>>, look: F) -> Self {
        Step {
            slots: slots.map(Mutex::new).collect(),
            queue: Mutex::new(Queue::default()),
            more: Condvar::new(),
            look,
        }
    }

    fn next(&self) -> Option<Task> {
        let mut q = lock(&self.queue);
        loop {
            if q.given < self.slots.len() {
                q.given += 1;
                q.open += 1;
                return Some(Task::Band(q.given - 1));
            }
            if let Some(w) = q.jobs.pop() {
                return Some(Task::Track(w));
            }
            if q.open == 0 {
                return None;
            }
            q = self.more.wait(q).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Takes part in the work until nothing is left to begin.
    fn work(&self, tools: &mut Tools) {
        while let Some(task) = self.next() {
            match task {
                Task::Band(k) => {
                    let mut looking = Looking {
                        step: self,
                        jobs: Vec::new(),
                    };
                    let Some(slot) = self.slots.get(k) else {
                        continue;
                    };
                    let Slot { band, frames, plan } = &mut *lock(slot);
                    (self.look)(band, frames, tools, plan);
                    let jobs = std::mem::take(&mut plan.jobs).into_iter().enumerate();
                    looking.jobs.extend(jobs.map(|(index, job)| Waiting {
                        size: job.size(),
                        band: k,
                        index,
                        job,
                    }));
                }
                Task::Track(mut w) => {
                    w.job.run(&mut tools.audio);
                    lock(&self.queue).done.push((w.band, w.index, w.job));
                }
            }
        }
    }

    /// Runs the step: `mine` on the calling thread, the rest on this one and on one more thread for every other set of `tools`.
    /// Gives the events to `emit` (with the index of the band) in the order of the bands and returns the first error.
    pub(crate) fn run(
        self,
        tools: &mut [Tools],
        mine: impl FnOnce(),
        mut emit: impl FnMut(usize, LiveEvent),
    ) -> Result<(), IqError> {
        if let Some((own, others)) = tools.split_first_mut() {
            std::thread::scope(|s| {
                for t in others {
                    s.spawn(|| self.work(t));
                }
                mine();
                self.work(own);
            });
        }
        let queue = self.queue.into_inner();
        let mut done = queue.unwrap_or_else(PoisonError::into_inner).done;
        done.sort_unstable_by_key(|d| (d.0, d.1));
        let mut done = done.into_iter().peekable();
        let mut res = Ok(());
        for (k, slot) in self.slots.into_iter().enumerate() {
            let Slot { band, mut plan, .. } =
                slot.into_inner().unwrap_or_else(PoisonError::into_inner);
            while let Some((_, _, job)) = done.next_if(|d| d.0 == k) {
                plan.jobs.push(job);
            }
            let mut events = Vec::new();
            res = res.and(band.collect(plan, &mut events));
            for event in events {
                emit(k, event);
            }
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::LiveConfig;
    use crate::trackdec::load_model;
    use cw_sim::iq::{render_iq, IqScene, IqStation};
    use std::path::Path;

    const RATE: u32 = 48_000;

    fn bands(n: usize) -> Vec<LiveBand> {
        let model = load_model(Path::new("../../models/cw-v1-s-v7")).unwrap();
        (0..n)
            .map(|_| {
                let mut c = LiveConfig::new(RATE, None);
                c.max_tracks = 0;
                LiveBand::new(c, model.clone()).unwrap()
            })
            .collect()
    }

    fn skipped(track: usize) -> LiveEvent {
        LiveEvent::Skipped {
            track: track as u32,
            bb_hz: 0.0,
            snr_db: 0.0,
        }
    }

    /// Runs one step over `bands` in which band `k` gets `k` frames and is looked at by `look`.
    fn step(
        bands: &mut [LiveBand],
        threads: usize,
        look: impl Fn(usize, &mut Plan) + Sync,
    ) -> (Result<(), IqError>, Vec<usize>) {
        let frames: Vec<Vec<Frame>> = (0..bands.len()).map(|k| vec![(0.0, 0.0); k]).collect();
        let slots = bands.iter_mut().zip(&frames).map(|(band, frames)| Slot {
            band,
            frames,
            plan: Plan::default(),
        });
        let mut tools: Vec<Tools> = (0..threads).map(|_| Tools::default()).collect();
        let mut out = Vec::new();
        let step = Step::new(
            slots,
            |_: &mut LiveBand, f: &[Frame], _: &mut Tools, plan: &mut Plan| look(f.len(), plan),
        );
        let mut mine = false;
        let res = step.run(&mut tools, || mine = true, |k, _| out.push(k));
        assert!(mine, "the part of the calling thread was not done");
        (res, out)
    }

    /// Bands that fail do not keep the others from being decoded: all events come, in the order of the bands, and the error is
    /// the first one in this order, whichever thread met it.
    #[test]
    fn a_step_reports_everything_and_the_first_error() {
        let mut b = bands(9);
        for threads in [1, 2, 4] {
            let (res, order) = step(&mut b, threads, |k, plan| {
                plan.event(skipped(k));
                if k == 3 || k == 7 {
                    plan.failed = Some(IqError::Invalid(format!("band {k}")));
                }
            });
            assert_eq!(order, (0..9).collect::<Vec<_>>());
            assert!(res.unwrap_err().to_string().contains("band 3"));
        }
    }

    /// A panic in one band ends the step as a panic; the other threads are not left waiting for the jobs of that band.
    #[test]
    fn a_panic_in_a_band_does_not_hang_the_step() {
        let mut b = bands(6);
        for threads in [1, 3] {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                step(&mut b, threads, |k, _| assert!(k != 2, "band 2 (expected)"))
            }));
            assert!(r.is_err());
        }
    }

    /// The strongest first; a decoded track counts [`KEEP_MARGIN_DB`] more; ties by band and track number.
    #[test]
    fn the_ranking_favours_the_decoded_and_breaks_ties_the_same_way() {
        let t = [
            (1, 5, 10.0, false),
            (0, 9, 10.0, false),
            (2, 1, 8.0, true),
            (0, 3, 10.0, false),
            (3, 1, 20.0, false),
        ];
        assert_eq!(rank_bands(t), [3, 2, 0, 0, 1]);
        assert!(rank_bands([]).is_empty());
    }

    /// The pool decodes two bands as their own `push` and `finish` do, and `max_tracks` ends the weakest tracks.
    #[test]
    fn the_pool_does_what_push_does_and_keeps_to_the_number_of_decoders() {
        let station = |offset_hz, snr_db| IqStation {
            text: "CQ TEST DE SP9ABC SP9ABC".into(),
            wpm: 28.0,
            offset_hz,
            snr_db,
            start_s: 0.2,
            repeat_gap_s: Some(0.5),
            carrier: false,
        };
        let x = render_iq(&IqScene {
            seed: 12,
            sample_rate: RATE,
            duration_s: 6.0,
            noise_dbfs: -40.0,
            stations: vec![station(-8_000.0, 14.0), station(9_000.0, 26.0)],
        });
        let text = |v: &[(usize, LiveEvent)], k: usize| {
            v.iter()
                .filter(|e| e.0 == k)
                .map(|e| format!("{:?}", e.1))
                .collect::<Vec<_>>()
        };
        let mut alone = bands(1);
        let mut want = Vec::new();
        alone[0].set_max_tracks(8);
        for piece in x.chunks(RATE as usize / 10) {
            alone[0].push(piece, &mut want).unwrap();
        }
        alone[0].finish(&mut want).unwrap();
        let want: Vec<_> = want.into_iter().map(|e| (0, e)).collect();
        assert!(want.iter().any(|e| matches!(e.1, LiveEvent::Opened { .. })));

        let mut two = bands(2);
        let mut pool = BandPool::new(2);
        let mut got = Vec::new();
        for piece in x.chunks(RATE as usize / 10) {
            let step = two.iter_mut().map(|band| BandStep {
                band,
                frames: piece,
                max_tracks: 8,
            });
            pool.step(step.collect(), &mut got).unwrap();
        }
        assert_eq!(two[0].active_tracks(), 2);
        // one decoder left: the weaker track of the second band ends
        let mut shed = Vec::new();
        let step = BandStep {
            band: &mut two[1],
            frames: &[],
            max_tracks: 1,
        };
        pool.step(vec![step], &mut shed).unwrap();
        assert_eq!(two[1].active_tracks(), 1);
        assert!(matches!(
            shed.last(),
            Some((
                0,
                LiveEvent::Closed {
                    reason: crate::live::CloseReason::Shed,
                    ..
                }
            ))
        ));
        pool.finish(two.iter_mut().take(1).collect(), &mut got)
            .unwrap();
        assert_eq!(text(&got, 0), text(&want, 0));
    }
}
