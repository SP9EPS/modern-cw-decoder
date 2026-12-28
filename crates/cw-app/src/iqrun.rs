//! The scan and decoding of an open IQ file running in a thread of the program (T43.4c, M43): [`IqRun`] steps a
//! [`cw_iq::job::IqJob`] and keeps what the window needs to show: how far the job is, the time up to which the events are final, the
//! events themselves (in file time) and, at the end, the tracks and the transmissions. The window polls it each frame and can stop it.
//! The results are those of `iq scan` and `iq decode` (the same code runs, see `cw_iq::job`).

use cw_decode::Model;
use cw_iq::decode::{TrackEvent, TracksDecoded};
use cw_iq::iqfile::IqReader;
use cw_iq::job::{IqJob, JobOptions, JobStep};
use cw_iq::progress::Flow;
use cw_iq::progress::Phase;
use cw_iq::scan::TrackLine;
use cw_iq::stats::{file_stats_progress, FileStats};
use cw_iq::trackdec::TrackContext;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Frames a step of the job works on (about 1.5 s of a 96 kHz file: the window hears of the progress several times a second).
const STEP_FRAMES: u64 = 1 << 17;

/// Where the run is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunPhase {
    /// Reading the statistics of the file (the level of every part).
    Stats,
    /// The scan of the spectrum for tracks.
    Scan,
    /// The decoding of the selected tracks.
    Decode,
    /// All done.
    Done,
    /// Stopped by the user; what was decoded up to then is kept.
    Aborted,
    /// Failed; the reason is in [`RunView::error`].
    Failed,
}

/// What the window sees of a run.
#[derive(Clone, Debug)]
pub struct RunView {
    /// The phase.
    pub phase: RunPhase,
    /// Units done and in the pass (frames).
    pub progress: (u64, u64),
    /// Seconds of the file up to which the events are final ([`IqJob::decode_frontier_s`]).
    pub frontier_s: f64,
    /// How many tracks are decoded (0 before the scan ends).
    pub decoding: usize,
    /// The reason of a failure.
    pub error: Option<String>,
    /// Number of events kept so far.
    pub events: usize,
}

#[derive(Default)]
struct Shared {
    view: Option<RunView>,
    events: Vec<TrackEvent>,
    tracks: Vec<TrackLine>,
    result: Option<TracksDecoded>,
}

/// A job running in a thread.
pub struct IqRun {
    shared: Arc<Mutex<Shared>>,
    abort: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

fn set(shared: &Mutex<Shared>, f: impl FnOnce(&mut Shared, &mut RunView)) {
    if let Ok(mut s) = shared.lock() {
        let mut v = s.view.take().unwrap_or(RunView {
            phase: RunPhase::Stats,
            progress: (0, 0),
            frontier_s: 0.0,
            decoding: 0,
            error: None,
            events: 0,
        });
        f(&mut s, &mut v);
        s.view = Some(v);
    }
}

fn run(
    path: &std::path::Path,
    model: Arc<Model>,
    context: Option<cw_engine::ContextConfig>,
    stats: Option<FileStats>,
    opts: JobOptions,
    shared: &Mutex<Shared>,
    abort: &AtomicBool,
) -> Result<(), String> {
    // the statistics are those the index of the file holds (the same numbers: one pass over the file less); without them the file is read
    // once here, and the stop is heard at every block
    let stats = match stats {
        Some(s) => s,
        None => {
            let mut reader = IqReader::open(path).map_err(|e| e.to_string())?;
            match file_stats_progress(&mut reader, &mut |p| {
                set(shared, |_, v| v.progress = (p.done, p.total));
                if abort.load(Ordering::Relaxed) {
                    Flow::Cancel
                } else {
                    Flow::Continue
                }
            }) {
                Ok(s) => s,
                Err(cw_iq::IqError::Cancelled) => {
                    set(shared, |_, v| v.phase = RunPhase::Aborted);
                    return Ok(());
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    };
    if abort.load(Ordering::Relaxed) {
        set(shared, |_, v| v.phase = RunPhase::Aborted);
        return Ok(());
    }
    let reader = IqReader::open(path).map_err(|e| e.to_string())?;
    let mut opts = opts;
    opts.keep_events = true;
    // the language model and the callsign book are read here, in the thread (the window does not wait for them)
    if let Some(cfg) = context {
        opts.context = Some(Arc::new(
            TrackContext::load(cfg).map_err(|e| e.to_string())?,
        ));
    }
    let mut job = IqJob::new(reader, stats, model, opts).map_err(|e| e.to_string())?;
    let mut aborted = false;
    loop {
        if abort.load(Ordering::Relaxed) {
            aborted = true;
            break;
        }
        let step = job.step(STEP_FRAMES).map_err(|e| e.to_string())?;
        let new_events = job.take_events();
        let frontier = job.decode_frontier_s();
        let decoding = job.decoding_tracks().len();
        let known = (decoding > 0).then(|| job.decoding_tracks().to_vec());
        set(shared, |s, v| {
            if let (true, Some(t)) = (s.tracks.is_empty(), known) {
                s.tracks = t;
            }
            s.events.extend(new_events);
            v.events = s.events.len();
            v.frontier_s = frontier;
            v.decoding = decoding;
            if let JobStep::More(p) = step {
                v.phase = if p.phase == Phase::Spectrum {
                    RunPhase::Scan
                } else {
                    RunPhase::Decode
                };
                v.progress = (p.done, p.total);
            }
        });
        if step == JobStep::Done {
            break;
        }
    }
    let tracks = job.decoding_tracks().to_vec();
    let rest = job.take_events();
    let out = job.finish();
    set(shared, |s, v| {
        s.events.extend(rest);
        if aborted {
            let unjudged = cw_iq::play::unjudged_rest(&s.events);
            s.events.extend(unjudged);
        }
        v.events = s.events.len();
        s.tracks = tracks;
        v.decoding = s.tracks.len();
        s.result = Some(out);
        if aborted {
            v.phase = RunPhase::Aborted;
        } else {
            v.phase = RunPhase::Done;
            v.progress = (v.progress.1, v.progress.1);
            v.frontier_s = f64::INFINITY;
        }
    });
    Ok(())
}

impl IqRun {
    /// Starts the scan and decoding of `path` (`opts`: the stretch, the sub-band, the level, the threads; `context`: the language model
    /// and the callsign book of the settings, read in the thread; `stats`: the statistics of the file from its index, read from the
    /// file when there are none) in a thread.
    pub fn start(
        path: PathBuf,
        model: Arc<Model>,
        context: Option<cw_engine::ContextConfig>,
        stats: Option<FileStats>,
        opts: JobOptions,
    ) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        set(&shared, |_, _| {});
        let abort = Arc::new(AtomicBool::new(false));
        let (s, a) = (shared.clone(), abort.clone());
        let handle = std::thread::Builder::new()
            .name("iq-run".into())
            .spawn(move || {
                if let Err(e) = run(&path, model, context, stats, opts, &s, &a) {
                    set(&s, |_, v| {
                        v.phase = RunPhase::Failed;
                        v.error = Some(e);
                    });
                }
            })
            .ok();
        if handle.is_none() {
            set(&shared, |_, v| {
                v.phase = RunPhase::Failed;
                v.error = Some("the thread of the decoding did not start".into());
            });
        }
        IqRun {
            shared,
            abort,
            handle,
        }
    }

    /// Asks the run to stop at the next step; what was decoded stays ([`RunPhase::Aborted`]).
    pub fn abort(&self) {
        self.abort.store(true, Ordering::Relaxed);
    }

    /// Whether the thread has ended (the tests wait for it).
    #[cfg(test)]
    pub fn ended(&self) -> bool {
        self.handle.as_ref().is_none_or(|h| h.is_finished())
    }

    /// Where the run is.
    pub fn view(&self) -> RunView {
        self.shared
            .lock()
            .ok()
            .and_then(|s| s.view.clone())
            .unwrap_or(RunView {
                phase: RunPhase::Failed,
                progress: (0, 0),
                frontier_s: 0.0,
                decoding: 0,
                error: Some("the state of the decoding is lost".into()),
                events: 0,
            })
    }

    /// The events so far with the time `until_s` or earlier (file time), a copy.
    pub fn events_until(&self, until_s: f64) -> Vec<TrackEvent> {
        self.shared.lock().map_or_else(
            |_| Vec::new(),
            |s| {
                s.events
                    .iter()
                    .filter(|e| cw_iq::decode::event_time(&e.event) <= until_s)
                    .cloned()
                    .collect()
            },
        )
    }

    /// The tracks that are decoded (known as soon as the scan is over), a copy.
    pub fn tracks(&self) -> Vec<TrackLine> {
        self.shared
            .lock()
            .map_or_else(|_| Vec::new(), |s| s.tracks.clone())
    }

    /// The tracks that were decoded and the transmissions, once the run has ended (also after a stop).
    pub fn result(&self) -> Option<(Vec<TrackLine>, TracksDecoded)> {
        let s = self.shared.lock().ok()?;
        let r = s.result.as_ref()?;
        Some((
            s.tracks.clone(),
            TracksDecoded {
                tx: r.tx.clone(),
                decoded: r.decoded,
                few_hits: r.few_hits,
                unmatched: r.unmatched,
                memory: r.memory,
                nbest: r.nbest.clone(),
            },
        ))
    }
}

impl Drop for IqRun {
    fn drop(&mut self) {
        // the thread hears the stop at its next step and ends by itself (the window does not wait for it)
        self.abort.store(true, Ordering::Relaxed);
        drop(self.handle.take());
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use cw_iq::iqfile::{IqHeader, IqWriter, SampleFormat};
    use cw_iq::trackdec::{load_model, DEFAULT_MODEL_DIR};
    use cw_sim::iq::{render_iq, IqScene, IqStation};
    use std::collections::BTreeMap;

    pub(crate) fn scene_file(tag: &str, seconds: f64) -> PathBuf {
        let stations: Vec<IqStation> = ["CQ CQ DE DL1ABC DL1ABC K", "CQ TEST DE OK1ABC OK1ABC"]
            .iter()
            .enumerate()
            .map(|(i, t)| IqStation {
                text: (*t).into(),
                wpm: 20.0,
                offset_hz: -20_000.0 + 15_000.0 * i as f64,
                snr_db: 25.0,
                start_s: 1.0 + 2.0 * i as f64,
                repeat_gap_s: Some(1.5),
                carrier: false,
            })
            .collect();
        let sc = IqScene {
            seed: 5,
            sample_rate: 96_000,
            duration_s: seconds,
            noise_dbfs: -50.0,
            stations,
        };
        let d = cw_testkit::temp_dir().join(format!("cw-app-iqrun-{}-{tag}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("s.wav");
        let spec = IqHeader {
            sample_rate: 96_000,
            format: SampleFormat::S16,
            center_hz: Some(7_048_000.0),
            start_unix: None,
        };
        let mut w = IqWriter::create(&p, &spec, BTreeMap::new()).unwrap();
        w.write(&render_iq(&sc)).unwrap();
        w.finish().unwrap();
        p
    }

    pub(crate) fn model() -> Arc<Model> {
        load_model(
            &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(DEFAULT_MODEL_DIR),
        )
        .unwrap()
    }

    fn wait(run: &IqRun) -> RunView {
        let t = std::time::Instant::now();
        while !run.ended() {
            assert!(t.elapsed().as_secs() < 300, "the run does not end");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        run.view()
    }

    #[test]
    fn a_run_ends_with_the_tracks_the_events_and_the_transmissions() {
        let p = scene_file("done", 20.0);
        let run = IqRun::start(
            p.clone(),
            model(),
            None,
            None,
            JobOptions {
                jobs: 2,
                ..JobOptions::default()
            },
        );
        let v = wait(&run);
        assert_eq!(v.phase, RunPhase::Done, "{v:?}");
        assert!(v.events > 0 && v.decoding >= 2, "{v:?}");
        let (tracks, out) = run.result().unwrap();
        assert_eq!(tracks.len(), v.decoding);
        assert!(!out.tx.is_empty());
        // the events up to a time are a part of all of them
        assert!(run.events_until(5.0).len() < run.events_until(1e9).len());
        assert_eq!(run.events_until(1e9).len(), v.events);
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn a_run_with_the_context_of_the_settings_ends_too() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let settings = crate::settings::Settings {
            context: true,
            ..crate::settings::Settings::default()
        };
        let Some(cfg) = settings.context_config_plain(None, &root) else {
            eprintln!("no language model in this tree: skipped");
            return;
        };
        let p = scene_file("ctx", 20.0);
        let run = IqRun::start(p.clone(), model(), Some(cfg), None, JobOptions::default());
        let v = wait(&run);
        assert_eq!(v.phase, RunPhase::Done, "{v:?}");
        assert!(v.events > 0);
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn an_abort_ends_the_run_and_keeps_what_was_decoded() {
        let p = scene_file("abort", 20.0);
        let run = IqRun::start(p.clone(), model(), None, None, JobOptions::default());
        run.abort();
        let v = wait(&run);
        assert!(
            matches!(v.phase, RunPhase::Aborted | RunPhase::Done),
            "{v:?}"
        );
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn the_statistics_of_the_index_give_the_same_run_as_reading_the_file() {
        let p = scene_file("stats", 12.0);
        let stats =
            file_stats_progress(&mut IqReader::open(&p).unwrap(), &mut |_| Flow::Continue).unwrap();
        let a = IqRun::start(p.clone(), model(), None, Some(stats), JobOptions::default());
        let b = IqRun::start(p.clone(), model(), None, None, JobOptions::default());
        let (va, vb) = (wait(&a), wait(&b));
        assert_eq!((va.phase, vb.phase), (RunPhase::Done, RunPhase::Done));
        assert_eq!(va.events, vb.events);
        assert_eq!(va.decoding, vb.decoding);
        assert_eq!(a.events_until(1e9).len(), b.events_until(1e9).len());
        // dropping a run does not wait for its thread
        let c = IqRun::start(p.clone(), model(), None, None, JobOptions::default());
        let t = std::time::Instant::now();
        drop(c);
        assert!(t.elapsed().as_millis() < 500);
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    #[test]
    fn a_missing_file_fails_with_a_reason() {
        let run = IqRun::start(
            PathBuf::from("/nonexistent/none.wav"),
            model(),
            None,
            None,
            JobOptions::default(),
        );
        let v = wait(&run);
        assert_eq!(v.phase, RunPhase::Failed);
        assert!(v.error.is_some());
    }
}
