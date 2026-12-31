//! The opening of a receiver on a thread of its own (T44.38). The helper loads the drivers of all receivers first, which takes seconds; the window
//! goes on meanwhile and takes the opened receiver when it comes ([`Opening::take`]). Dropping an [`Opening`] gives the start up: whatever comes
//! of it is closed in its thread and nobody hears of it.

use crate::job::Job;
use crate::making::Made;
use crate::sdr::{self, Fault, SdrRun, SdrSettings};
use cw_decode::Model;
use cw_engine::{AudioSource, ContextConfig, EngineConfig};
use cw_iq::trackdec::TrackContext;
use cw_sdr::{LinkState, Receiver};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long the thread waits for the device behind an open receiver to answer; a driver takes at most the 10 s of the helper protocol.
const DEVICE_WAIT: Duration = Duration::from_secs(11);
/// How often it looks.
const LOOK: Duration = Duration::from_millis(5);

/// What is to be opened.
pub struct Ask {
    /// The settings of the receiver.
    pub settings: SdrSettings,
    /// Where the program is.
    pub exe_dir: Option<PathBuf>,
    /// `false`: the Demo runs as fast as it is read (the tests).
    pub realtime: bool,
    /// What it is for.
    pub what: What,
    /// The thread that has the device now and is letting go of it (the SDR in the background).
    pub before: Option<Arc<JoinHandle<()>>>,
    /// How long the helper may take to greet.
    pub hello_wait: Duration,
}

/// What a receiver is opened for.
pub enum What {
    /// The receiver mode: the engine is made on the same thread, as soon as the receiver is there (T44.42).
    Receiver(Box<EngineConfig>),
    /// The band mode: the folder of its model (none: a band of RTTY) and the context of its decoders.
    Band(Option<PathBuf>, Option<Box<ContextConfig>>),
}

/// The context of the decoders of the band mode, and what it was loaded from.
pub struct LoadedContext {
    /// Its configuration; `None` = the decoders have no context.
    pub of: Option<ContextConfig>,
    /// `None` too when it cannot be loaded: the band works without it.
    pub context: Option<Arc<TrackContext>>,
}

/// An open receiver.
pub enum Opened {
    /// For the receiver mode: what the engine reads, the run the window keeps and the engine.
    Receiver(Box<dyn AudioSource>, SdrRun, Box<Made>),
    /// For the band mode: the receiver, the name of the device (empty for the Demo), the model (none: RTTY) and the context.
    Band(Receiver, String, Option<Arc<Model>>, LoadedContext),
}

/// An open receiver, or why there is none.
pub type Answer = Result<Opened, Fault>;

/// A start that is under way.
pub struct Opening {
    /// The settings it was asked with.
    pub asked: SdrSettings,
    /// It is for the band mode.
    pub band: bool,
    job: Job<Answer>,
}

impl Opening {
    /// Starts to open what `ask` says.
    pub fn start(ask: Ask) -> Opening {
        let (asked, band) = (ask.settings.clone(), matches!(ask.what, What::Band(..)));
        let job = Job::start("sdr-open", move |place| {
            // held until the receiver is taken or closed again: the next start does not meet the helper of this one
            let _turn = sdr::HelperTurn::of(&ask.settings);
            place.leave(open(&ask, &|| place.over()));
        });
        Opening { asked, band, job }
    }

    /// Whether the start is still what the settings ask for: the source, the mode, the receiver and the rate cannot change under it.
    pub fn fits(&self, now: &SdrSettings) -> bool {
        let of = |s: &SdrSettings| (s.use_sdr, s.mode.clone(), s.device.clone(), s.rate);
        of(&self.asked) == of(now) && self.asked.label == now.label
    }

    /// The answer, when it is there.
    pub fn take(&self) -> Option<Answer> {
        self.job.take().map(said)
    }

    /// Waits for the answer (before the window is there, and the tests).
    pub fn wait(&self) -> Answer {
        said(self.job.wait())
    }
}

/// The answer of the thread; the words of one that left none are a fault as well.
fn said(answer: Result<Answer, String>) -> Answer {
    answer.unwrap_or_else(|why| Err(Fault::Said(why)))
}

/// Waits until the device behind an open receiver has answered, so that a Stop before that has nothing to wait for in the window. A device that
/// refused its first opening is not tried again: the answer is `NotOpened`, and the caller closes the receiver.
fn answered(name: &str, over: &dyn Fn() -> bool, link: &dyn Fn() -> Link) -> Result<(), Fault> {
    let since = Instant::now();
    loop {
        let (state, frames, why) = link();
        match state {
            LinkState::Connecting if !over() && since.elapsed() < DEVICE_WAIT => {
                std::thread::sleep(LOOK);
            }
            LinkState::Reconnecting if frames == 0 => {
                return Err(Fault::NotOpened {
                    name: name.to_string(),
                    why,
                })
            }
            _ => return Ok(()),
        }
    }
}

/// The state of the link, the frames that have come and the last fault of the device.
type Link = (LinkState, u64, String);

/// Opens the receiver.
fn open(ask: &Ask, over: &dyn Fn() -> bool) -> Answer {
    if let Some(old) = &ask.before {
        crate::ears::wait_until_free(old);
    }
    if over() {
        return Err(Fault::GivenUp);
    }
    let from = sdr::From {
        exe_dir: ask.exe_dir.as_deref(),
        hello_wait: ask.hello_wait,
        over,
    };
    match &ask.what {
        What::Receiver(cfg) => {
            let (source, run) = sdr::open(&ask.settings, &from, ask.realtime)?;
            answered(&run.name, over, &|| {
                let s = run.handle.status(Instant::now());
                (s.link, s.counters.frames, s.error)
            })?;
            if over() {
                return Err(Fault::GivenUp);
            }
            // (a failure closes the receiver here)
            let made = Made::new((**cfg).clone()).map_err(|e| Fault::Other(e.to_string()))?;
            Ok(Opened::Receiver(source, run, Box::new(made)))
        }
        What::Band(dir, context) => {
            let model = dir
                .as_ref()
                .map(|dir| cw_iq::trackdec::load_model(dir))
                .transpose()
                .map_err(|e| Fault::Other(e.to_string()))?;
            let (rx, name, _rate) = sdr::open_band(&ask.settings, &from, ask.realtime)?;
            let seen = rx.monitor();
            answered(&name, over, &|| {
                let frames = seen.counters().snapshot().frames;
                (seen.link_state(), frames, seen.last_fault())
            })?;
            if over() {
                return Err(Fault::GivenUp);
            }
            let of = context.as_deref().cloned();
            let context = of
                .clone()
                .and_then(|c| TrackContext::load(c).ok().map(Arc::new));
            let context = LoadedContext { of, context };
            Ok(Opened::Band(rx, name, model, context))
        }
    }
}
