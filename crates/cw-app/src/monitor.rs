//! The input monitor of the Learn area (M49, T49.4): the sound that goes to the decoder is also played on an output device with a
//! small delay, and kept for five minutes so that the learner can hear the last seconds again, pause, and come back to the live
//! sound. The decoding does not change: the decoder gets the live audio as it always did ([`TapSource`] only copies it).
//!
//! The logic (the buffer, the transport) is `cw_audio::monitor`; here are the copy of the input ([`TapSource`]), the part that feeds
//! an output with it ([`Core`], which only talks to a [`Sink`], so a test needs no sound device) and the thread that owns the
//! output device ([`Monitor`]). The live sound and a replay never play together: there is one stream to the output.

use cw_audio::monitor::{time_of, Decimator, Mode, ReplayBuffer, Transport, RATE};
use cw_audio::Playback;
use cw_engine::AudioSource;
use cw_lang::magnify::{Refusal, Selection, MARGIN_S};
use cw_stretch::farnsworth::Gap;
use cw_stretch::{Farnsworth, Stretcher, ToneShifter};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Seconds of sound the output holds ahead while a replay plays (the live sound is pushed as it comes).
const QUEUE_S: f64 = 0.25;
/// More than this much waiting in the output while live: the output clock is slower than the input's, the rest is dropped.
const LIVE_QUEUE_MAX_S: f64 = 0.5;
/// How much earlier than the first letter of the word "from the last word" starts, seconds.
pub const WORD_LEAD_S: f64 = 0.4;
/// How often the thread looks at the input, ms.
const POLL_MS: u64 = 10;
/// The wait before a failed output is tried again.
const RETRY: Duration = Duration::from_secs(3);

/// Passes the audio to the engine and copies it to the monitor. It never blocks and never allocates; a monitor that does not keep up
/// loses samples of its copy, not of the engine's.
pub struct TapSource {
    inner: Box<dyn AudioSource>,
    tap: rtrb::Producer<f32>,
}

impl TapSource {
    /// Wraps `inner`; the copy goes to `tap`.
    pub fn new(inner: Box<dyn AudioSource>, tap: rtrb::Producer<f32>) -> Self {
        TapSource { inner, tap }
    }
}

impl AudioSource for TapSource {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        let n = self.inner.read(buf);
        for s in &buf[..n] {
            let _ = self.tap.push(*s);
        }
        n
    }

    fn is_finished(&self) -> bool {
        self.inner.is_finished()
    }

    fn take_discontinuity(&mut self) -> bool {
        self.inner.take_discontinuity()
    }

    fn take_hole(&mut self) -> Option<f64> {
        self.inner.take_hole()
    }
}

/// A place the sound is played on (the output device; a test double in the tests).
pub trait Sink {
    /// Seconds of sound waiting to be played.
    fn queued_s(&self) -> f64;
    /// Queues sound (8 kHz); returns how many samples were taken.
    fn push(&mut self, audio: &[f32]) -> usize;
    /// Drops what is queued.
    fn flush(&mut self);
}

impl Sink for Playback {
    fn queued_s(&self) -> f64 {
        Playback::queued_s(self)
    }
    fn push(&mut self, audio: &[f32]) -> usize {
        Playback::push(self, audio)
    }
    fn flush(&mut self) {
        Playback::flush(self);
    }
}

/// What the window shows of the monitor.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    /// What the learner hears.
    pub mode: Mode,
    /// How far behind the live sound, seconds (0 when live).
    pub lag_s: f64,
    /// The stream time of the sound that is heard now while it is not the live sound: the text shows what the sound has reached.
    pub heard_s: Option<f64>,
    /// The stream time of the live sound.
    pub head_s: f64,
    /// The speed of a replay.
    pub speed: f32,
    /// A loop is in force (T49.11): the sound heard is a fragment that begins again.
    pub looping: bool,
    /// Why the output cannot be used, if it cannot.
    pub error: Option<String>,
    /// The stream time of the oldest sound the buffer still holds (T50.7: a selection older than this has expired).
    pub oldest_s: f64,
    /// The sound of a selection is being played (T50.7).
    pub clip_playing: bool,
}

impl Default for View {
    fn default() -> Self {
        View {
            mode: Mode::Live,
            lag_s: 0.0,
            heard_s: None,
            head_s: 0.0,
            speed: 1.0,
            looping: false,
            error: None,
            oldest_s: 0.0,
            clip_playing: false,
        }
    }
}

/// The buffer, the transport and the pump that moves the sound to the output.
pub struct Core {
    buf: ReplayBuffer,
    dec: Decimator,
    tr: Transport,
    /// The live sound is played (replays and pauses work whatever this says).
    on: bool,
    chunk: Vec<f32>,
    /// The time stretch of a replay slower than the sound (T49.5): made when such a replay starts, dropped with it. The play
    /// position of the transport is then the place the stretcher has read up to, not the place that is heard.
    stretch: Option<Stretcher>,
    /// Stretched sound the output did not take yet.
    pending: Vec<f32>,
    /// Scratch for what the stretcher gives out.
    made: Vec<f32>,
    /// The own tone (T49.10): the station played at the tone the learner chose. It works on the source samples before the output and
    /// before the stretcher, so a replay at any speed has it too. One stream: `reset` at every jump of the play position.
    shift: ToneShifter,
    /// The sound of a selection that is being played (T50.7) and how much of it the output has taken. While it plays the live sound is
    /// skipped, so the two do not mix.
    clip: Option<(Vec<f32>, usize)>,
    /// Farnsworth (T49.20): the gaps of the plan are made longer in a replay. Made with the stretcher when a replay starts and dropped
    /// with it; it comes before the stretcher, so the play position of the transport is the place it has read up to.
    farns: Option<Farnsworth>,
    /// Farnsworth is on: a replay goes through [`Farnsworth`] (the live sound never does).
    farns_on: bool,
    /// The gaps to lengthen (source samples), as the window last sent them.
    gap_plan: Vec<Gap>,
    /// Scratch for what [`Farnsworth`] gives out.
    fmade: Vec<f32>,
}

/// Source samples given to the stretcher at a time.
const STRETCH_CHUNK: usize = 400;

impl Core {
    /// A core for input of `rate` Hz with the live monitor `on`.
    pub fn new(rate: u32, on: bool) -> Self {
        Core::with_buffer(rate, on, ReplayBuffer::new())
    }

    /// The same with a given buffer (the tests use a short one).
    pub fn with_buffer(rate: u32, on: bool, buf: ReplayBuffer) -> Self {
        Core {
            buf,
            dec: Decimator::new(rate),
            tr: Transport::new(),
            on,
            chunk: vec![0.0; 2048],
            stretch: None,
            pending: Vec::new(),
            made: Vec::new(),
            shift: ToneShifter::new(),
            clip: None,
            farns: None,
            farns_on: false,
            gap_plan: Vec::new(),
            fmade: Vec::new(),
        }
    }

    /// Cuts the sound of a selection out of the buffer, with [`MARGIN_S`] before and after it as far as the buffer has them (T50.7).
    /// Returns the samples, the number of the samples before the selection (`lead`) and the length of the selection. The buffer is not
    /// changed and the live sound is not touched, so the main reading is not affected.
    pub fn clip(&self, sel: &Selection) -> ClipReply {
        sel.check(time_of(self.buf.oldest()), time_of(self.buf.head()))?;
        let rate = f64::from(RATE);
        let first = (sel.t0 * rate).round() as u64;
        let last = ((sel.t1 * rate).round() as u64).min(self.buf.head());
        let margin = (MARGIN_S * rate).round() as u64;
        let from = first.saturating_sub(margin).max(self.buf.oldest());
        let to = (last + margin).min(self.buf.head());
        let mut out = vec![0.0f32; (to - from) as usize];
        let got = self.buf.read(from, &mut out);
        out.truncate(got);
        let lead = (first.max(from) - from) as usize;
        let len =
            (last.saturating_sub(first.max(from)) as usize).min(out.len().saturating_sub(lead));
        if len == 0 {
            return Err(Refusal::NoSamples);
        }
        Ok((out, lead, len))
    }

    /// Plays the made sound of a selection (it replaces one that plays); the live sound is silent meanwhile.
    pub fn play_clip(&mut self, audio: Vec<f32>, sink: Option<&mut dyn Sink>) {
        flush(sink);
        self.clip = if audio.is_empty() {
            None
        } else {
            Some((audio, 0))
        };
    }

    /// Stops the sound of a selection.
    pub fn stop_clip(&mut self, sink: Option<&mut dyn Sink>) {
        if self.clip.take().is_some() {
            flush(sink);
        }
    }

    /// Moves the sound of a selection to the output; true while it is not all given.
    fn pump_clip(&mut self, sink: Option<&mut dyn Sink>) {
        // the live sound goes by
        if self.tr.live() {
            self.tr.live_now(&self.buf);
        }
        let Some(s) = sink else {
            self.clip = None;
            return;
        };
        if let Some((audio, at)) = self.clip.as_mut() {
            *at += s.push(&audio[*at..]);
            if *at >= audio.len() {
                self.clip = None;
            }
        }
    }

    /// The tone of the station that is followed and the tone to play, Hz (`None`: the sound is played as it is, with a cross-fade of 10 ms
    /// into or out of the shift, T49.21). A shifter that becomes active starts with no history, so nothing stale is heard.
    pub fn set_tone(&mut self, station: Option<f64>, target: Option<f64>) {
        let was = self.shift.busy();
        self.shift.set_station(station);
        self.shift.set_target(target);
        if !was && self.shift.active() {
            self.shift.reset();
        }
    }

    /// Drops the stretcher and what it made that was not played (a new place, a pause, "Live").
    fn drop_stretch(&mut self) {
        self.stretch = None;
        self.farns = None;
        self.pending.clear();
        // the place of the sound changes with it: the filter of the own tone begins again
        self.shift.reset();
    }

    /// Whether a replay is slower than the sound.
    fn slow(&self) -> bool {
        self.tr.speed() < 0.999
    }

    /// Whether a replay goes through a stage (the stretcher, Farnsworth) and not straight from the buffer.
    fn staged(&self) -> bool {
        self.slow() || self.farns_on
    }

    /// Farnsworth on or off with the gaps to lengthen (T49.20). A change of `on` in a replay goes on from the sound that is heard now, as a
    /// change of the speed does; a new plan alone only reaches the gaps that are not played yet.
    pub fn set_farnsworth(&mut self, on: bool, plan: Vec<Gap>, sink: Option<&mut dyn Sink>) {
        self.gap_plan = plan;
        if on == self.farns_on {
            if let Some(f) = self.farns.as_mut() {
                f.set_plan(self.gap_plan.clone());
            }
            return;
        }
        match self.tr.mode() {
            Mode::Replay => {
                let heard = self.heard(sink.as_deref());
                self.drop_stretch();
                self.farns_on = on;
                self.tr.seek(&self.buf, heard);
                flush(sink);
            }
            Mode::Paused | Mode::Live => {
                self.drop_stretch();
                self.farns_on = on;
            }
        }
    }

    /// The speed of a replay now.
    #[cfg(test)]
    pub fn speed(&self) -> f32 {
        self.tr.speed()
    }

    /// Sets the speed of a replay (T49.5: 1.0, 0.75, 0.5, 0.35). A replay that is playing goes on from the sound that is heard now at
    /// the new speed; a pause and the live sound keep it for the next replay.
    pub fn set_speed(&mut self, speed: f32, sink: Option<&mut dyn Sink>) {
        let was = self.tr.speed();
        self.tr.set_speed(speed);
        if (self.tr.speed() - was).abs() < 1e-6 {
            return;
        }
        match self.tr.mode() {
            Mode::Replay => {
                let heard = self.heard(sink.as_deref());
                self.drop_stretch();
                // goes on from the sound that is heard; a loop stays a loop
                self.tr.seek(&self.buf, heard);
                flush(sink);
            }
            Mode::Paused => self.drop_stretch(),
            Mode::Live => {}
        }
    }

    /// New input (any rate the core was made for).
    pub fn input(&mut self, samples: &[f32]) {
        self.dec.process(samples, &mut self.buf);
    }

    /// Switches the live monitor.
    pub fn set_on(&mut self, on: bool, sink: Option<&mut dyn Sink>) {
        if self.on && !on && self.tr.live() {
            if let Some(s) = sink {
                s.flush();
            }
        }
        if on && !self.on {
            // the live sound was not passed through the filter meanwhile
            self.shift.reset();
        }
        self.on = on;
    }

    /// Whether an output is needed now: the live monitor is on or a replay or pause is in force.
    pub fn needs_output(&self) -> bool {
        self.clip.is_some() || self.on || !self.tr.live()
    }

    /// The sample that is being heard now: the play position minus what waits in the output. In a loop it is a sample of the fragment (what
    /// waits in the output may be from the end of the fragment while the position has wrapped, or the stretcher may have gone on past the end).
    fn heard(&self, sink: Option<&dyn Sink>) -> u64 {
        let queued = sink.map_or(0.0, Sink::queued_s) * f64::from(RATE);
        if let Some(f) = &self.farns {
            // Farnsworth: the place of the output (in the stretcher's numbers when there is one) mapped back to the source
            let waiting = queued + self.pending.len() as f64;
            let fo = match &self.stretch {
                Some(st) => st.source_pos() - waiting * st.speed(),
                None => f.out_len() as f64 - waiting,
            };
            let p = f.to_source(fo).max(0.0);
            return if self.tr.is_looping() {
                self.tr.in_loop(p).max(0.0) as u64
            } else {
                p as u64
            };
        }
        if self.tr.is_looping() {
            let waiting = queued + self.pending.len() as f64;
            let p = match &self.stretch {
                Some(st) => st.source_pos() - waiting * st.speed(),
                None => self.tr.pos() as f64 - waiting,
            };
            return self.tr.in_loop(p).max(0.0) as u64;
        }
        match &self.stretch {
            // the stretcher knows where the next sound it gives out belongs; what waits in `pending` and in the output is before it
            Some(st) => {
                let waiting = queued + self.pending.len() as f64;
                (st.source_pos() - waiting * st.speed()).max(0.0) as u64
            }
            None => self
                .tr
                .pos()
                .saturating_sub(queued as u64 + self.pending.len() as u64),
        }
    }

    /// Plays the last `seconds` again.
    pub fn replay_last(&mut self, seconds: f64, sink: Option<&mut dyn Sink>) {
        self.drop_stretch();
        self.tr.replay_last(&self.buf, seconds);
        flush(sink);
    }

    /// Plays on from the word that began at stream time `t_s`.
    pub fn replay_from_time(&mut self, t_s: f64, sink: Option<&mut dyn Sink>) {
        self.drop_stretch();
        self.tr.replay_from_time(&self.buf, t_s, WORD_LEAD_S);
        flush(sink);
    }

    /// Plays on from exactly stream time `t_s` (no lead before it): a click on the trace of speed and strength (T49.15) and the steps of the
    /// automatic pace (T49.16).
    pub fn seek_time(&mut self, t_s: f64, sink: Option<&mut dyn Sink>) {
        self.drop_stretch();
        self.tr.replay_from_time(&self.buf, t_s, 0.0);
        flush(sink);
    }

    /// The end of a new loop: the sound that is heard now (the head of the buffer while it is the live sound).
    fn loop_end_sample(&self, sink: Option<&dyn Sink>) -> u64 {
        if self.tr.live() {
            self.buf.head()
        } else {
            self.heard(sink)
        }
    }

    /// Plays the last `seconds` before the sound that is heard now in a loop (T49.11); false (nothing changes) when the fragment is shorter than
    /// `cw_audio::monitor::MIN_LOOP_S`.
    pub fn loop_last(&mut self, seconds: f64, sink: Option<&mut dyn Sink>) -> bool {
        let end = self.loop_end_sample(sink.as_deref());
        let back = (seconds.max(0.0) * f64::from(RATE)) as u64;
        self.start_loop(end.saturating_sub(back), end, sink)
    }

    /// Plays in a loop from the word that began at stream time `t_s` (`WORD_LEAD_S` earlier) to the sound that is heard now.
    pub fn loop_from_time(&mut self, t_s: f64, sink: Option<&mut dyn Sink>) -> bool {
        let end = self.loop_end_sample(sink.as_deref());
        let start = ((t_s - WORD_LEAD_S).max(0.0) * f64::from(RATE)) as u64;
        self.start_loop(start, end, sink)
    }

    fn start_loop(&mut self, start: u64, end: u64, sink: Option<&mut dyn Sink>) -> bool {
        if !self.tr.start_loop(&self.buf, start, end) {
            return false;
        }
        self.drop_stretch();
        flush(sink);
        true
    }

    /// Ends the loop: back to the live sound.
    pub fn loop_end(&mut self, sink: Option<&mut dyn Sink>) {
        self.live(sink);
    }

    /// Pauses at the sound that is heard now (a pause at the live sound lets the lag grow).
    pub fn pause(&mut self, sink: Option<&mut dyn Sink>) {
        let heard = self.heard(sink.as_deref());
        self.drop_stretch();
        self.tr.pause(&self.buf, heard);
        flush(sink);
    }

    /// Goes on after a pause.
    pub fn resume(&mut self) {
        self.tr.resume(&self.buf);
    }

    /// Pause when playing, resume when paused.
    pub fn toggle_pause(&mut self, sink: Option<&mut dyn Sink>) {
        if self.tr.mode() == Mode::Paused {
            self.resume();
        } else {
            self.pause(sink);
        }
    }

    /// Back to the live sound.
    pub fn live(&mut self, sink: Option<&mut dyn Sink>) {
        if !self.tr.live() {
            self.drop_stretch();
            self.tr.live_now(&self.buf);
            flush(sink);
        }
    }

    /// Moves sound to the output: the live sound as it comes (when the monitor is on), or the past up to a little ahead.
    pub fn pump(&mut self, sink: Option<&mut dyn Sink>) {
        if self.clip.is_some() {
            self.pump_clip(sink);
            return;
        }
        let Some(s) = sink else {
            // no output: the live sound goes by, a replay waits
            if self.tr.live() {
                self.drop_stretch();
                self.tr.live_now(&self.buf);
            }
            return;
        };
        match self.tr.mode() {
            Mode::Paused => {}
            Mode::Live if !self.on => {
                self.drop_stretch();
                self.tr.live_now(&self.buf);
            }
            Mode::Live => {
                // a stretched replay that ran up to the head: what it made comes first
                if !self.pending.is_empty() {
                    let taken = s.push(&self.pending);
                    self.pending.drain(..taken);
                    if !self.pending.is_empty() {
                        return;
                    }
                }
                self.stretch = None;
                self.farns = None;
                if s.queued_s() > LIVE_QUEUE_MAX_S {
                    self.tr.live_now(&self.buf);
                    self.shift.reset();
                    return;
                }
                self.feed(s, usize::MAX);
            }
            Mode::Replay => {
                let room = ((QUEUE_S - s.queued_s()).max(0.0) * f64::from(RATE)) as usize;
                if self.staged() {
                    self.feed_stretched(s, room);
                } else {
                    self.feed(s, room);
                }
            }
        }
    }

    /// The replay at a speed below 1: the sound is read from the buffer, stretched and given to the output, up to `room` samples
    /// ahead (what the output may still take now).
    fn feed_stretched(&mut self, sink: &mut dyn Sink, mut room: usize) {
        if self.farns_on && self.farns.is_none() {
            let mut f = Farnsworth::new();
            f.set_plan(self.gap_plan.clone());
            self.farns = Some(f);
        }
        if self.slow() && self.stretch.is_none() {
            // with Farnsworth the stretcher works on its output: numbered from 0
            let origin = if self.farns.is_some() {
                0
            } else {
                self.tr.pos()
            };
            self.stretch = Some(Stretcher::new(f64::from(self.tr.speed()), origin));
        }
        let mut chunk = [0.0f32; STRETCH_CHUNK];
        loop {
            // what is waiting goes first
            if !self.pending.is_empty() {
                let m = self.pending.len().min(room);
                if m == 0 {
                    return;
                }
                let taken = sink.push(&self.pending[..m]);
                self.pending.drain(..taken);
                room -= taken;
                if !self.pending.is_empty() {
                    return;
                }
            }
            if room == 0 {
                return;
            }
            let n = self.tr.available(&self.buf, chunk.len());
            let at = self.tr.pos();
            let got = self.buf.read(at, &mut chunk[..n]);
            if got == 0 {
                return;
            }
            self.tr.advance(&self.buf, got);
            // the ends of the fragment of a loop fade (T49.11), before the tone and the stretcher: the stream they get has no click
            self.tr.fade(at, &mut chunk[..got]);
            // the own tone goes before the stretcher: it works on the source samples in order, whatever the speed
            self.shift.process(&mut chunk[..got]);
            self.made.clear();
            match (self.farns.as_mut(), self.stretch.as_mut()) {
                (Some(f), Some(st)) => {
                    self.fmade.clear();
                    f.push_at(at, &chunk[..got], &mut self.fmade);
                    st.push(&self.fmade, &mut self.made);
                }
                (Some(f), None) => f.push_at(at, &chunk[..got], &mut self.made),
                (None, Some(st)) => st.push(&chunk[..got], &mut self.made),
                (None, None) => self.made.extend_from_slice(&chunk[..got]),
            }
            self.pending.extend_from_slice(&self.made);
        }
    }

    fn feed(&mut self, sink: &mut dyn Sink, mut want: usize) {
        // what the own tone shifted and the output did not take goes first, also when the tone was switched off meanwhile
        if !self.pending.is_empty() {
            let m = self.pending.len().min(want);
            let taken = sink.push(&self.pending[..m]);
            self.pending.drain(..taken);
            want -= taken.min(want);
            if !self.pending.is_empty() {
                return;
            }
        }
        // also while the shift fades out: the sound goes through it until the plain sound is all that is left
        if self.shift.busy() {
            return self.feed_shifted(sink, want);
        }
        while want > 0 {
            let n = self.tr.available(&self.buf, want.min(self.chunk.len()));
            if n == 0 {
                break;
            }
            let at = self.tr.pos();
            let got = self.buf.read(at, &mut self.chunk[..n]);
            self.tr.fade(at, &mut self.chunk[..got]);
            let taken = sink.push(&self.chunk[..got]);
            self.tr.advance(&self.buf, taken);
            want -= taken.min(want);
            if taken < got {
                break;
            }
        }
    }

    /// The same as [`Core::feed`] with the own tone: the samples are shifted as they are read, so the play position moves by what was read
    /// and what the output did not take waits in `pending` (and counts as not yet heard).
    fn feed_shifted(&mut self, sink: &mut dyn Sink, mut want: usize) {
        while want > 0 {
            let n = self.tr.available(&self.buf, want.min(self.chunk.len()));
            if n == 0 {
                break;
            }
            let at = self.tr.pos();
            let got = self.buf.read(at, &mut self.chunk[..n]);
            if got == 0 {
                break;
            }
            self.tr.fade(at, &mut self.chunk[..got]);
            self.shift.process(&mut self.chunk[..got]);
            self.tr.advance(&self.buf, got);
            let taken = sink.push(&self.chunk[..got]);
            want -= taken.min(want);
            if taken < got {
                self.pending.extend_from_slice(&self.chunk[taken..got]);
                break;
            }
        }
    }

    /// What the window shows.
    pub fn view(&self, sink: Option<&dyn Sink>) -> View {
        let mode = self.tr.mode();
        let heard = self.heard(sink);
        let lag = if mode == Mode::Live {
            0
        } else {
            self.buf.head().saturating_sub(heard)
        };
        View {
            mode,
            lag_s: time_of(lag),
            heard_s: (mode != Mode::Live).then(|| time_of(heard)),
            head_s: time_of(self.buf.head()),
            speed: self.tr.speed(),
            looping: self.tr.is_looping(),
            error: None,
            oldest_s: time_of(self.buf.oldest()),
            clip_playing: self.clip.is_some(),
        }
    }
}

fn flush(sink: Option<&mut dyn Sink>) {
    if let Some(s) = sink {
        s.flush();
    }
}

/// The answer to a request for the sound of a selection: the samples, the number of them before the selection, the length of the selection; or why not.
pub type ClipReply = Result<(Vec<f32>, usize, usize), Refusal>;

/// What the window asks of the monitor thread.
#[derive(Clone, Debug)]
pub enum Cmd {
    /// The live monitor on or off.
    On(bool),
    /// The volume, 0 to 1.
    Volume(f32),
    /// The output device (`None`: the system default); the output is opened again.
    Device(Option<String>),
    /// The last seconds again.
    ReplayLast(f64),
    /// From the word that began at this stream time.
    ReplayFromTime(f64),
    /// From exactly this stream time (no lead).
    SeekTime(f64),
    /// Pause, or go on when paused.
    TogglePause,
    /// Back to live.
    Live,
    /// The speed of a replay (T49.5): 1.0, 0.75, 0.5 or 0.35 (the automatic pace of T49.16 asks for any step of 0.05).
    Speed(f32),
    /// The last seconds before the sound that is heard, played in a loop (T49.11).
    LoopLast(f64),
    /// From the word that began at this stream time to the sound that is heard, in a loop.
    LoopFromTime(f64),
    /// The loop ends: back to live.
    LoopEnd,
    /// The own tone (T49.10): the tone of the station that is followed and the tone to play, Hz; `None` is "as it is".
    Tone(Option<f64>, Option<f64>),
    /// Farnsworth (T49.20): on or off, and the gaps (source samples) that are made longer in a replay.
    Farnsworth(bool, Vec<Gap>),
    /// The sound of a selection (T50.7): cut out of the buffer and sent back; the reply is the samples, the lead and the length, or why not.
    Clip(Sender<ClipReply>, Selection),
    /// Plays the made sound of a selection (8 kHz).
    PlayClip(Vec<f32>),
    /// Stops the sound of a selection.
    StopClip,
}

/// The monitor thread: it reads the copy of the input, keeps the buffer and plays on the output device.
pub struct Monitor {
    tx: Sender<Cmd>,
    view: Arc<Mutex<View>>,
    quit: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Monitor {
    /// Starts the thread for input of `rate` Hz that arrives through `tap`.
    pub fn spawn(
        tap: rtrb::Consumer<f32>,
        rate: u32,
        device: Option<String>,
        volume: f32,
        on: bool,
    ) -> Monitor {
        let (tx, rx) = mpsc::channel();
        let view = Arc::new(Mutex::new(View::default()));
        let quit = Arc::new(AtomicBool::new(false));
        let (v, q) = (Arc::clone(&view), Arc::clone(&quit));
        let join = std::thread::Builder::new()
            .name("cw-monitor".into())
            .spawn(move || run(tap, rate, device, volume, on, rx, v, q))
            .ok();
        Monitor {
            tx,
            view,
            quit,
            join,
        }
    }

    /// Sends a command.
    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }

    /// What the window shows now.
    pub fn view(&self) -> View {
        self.view.lock().map(|v| v.clone()).unwrap_or_default()
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Relaxed);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// The body of the thread.
#[allow(clippy::too_many_arguments)]
fn run(
    mut tap: rtrb::Consumer<f32>,
    rate: u32,
    mut device: Option<String>,
    mut volume: f32,
    on: bool,
    rx: Receiver<Cmd>,
    shared: Arc<Mutex<View>>,
    quit: Arc<AtomicBool>,
) {
    let mut core = Core::new(rate, on);
    let mut pb: Option<Playback> = None;
    let mut error: Option<String> = None;
    let mut next_try = Instant::now();
    let mut scratch = vec![0.0f32; 8192];
    while !quit.load(Ordering::Relaxed) {
        // the copy of the input into the buffer
        loop {
            let n = tap.slots().min(scratch.len());
            if n == 0 {
                break;
            }
            let mut got = 0;
            while got < n {
                match tap.pop() {
                    Ok(s) => {
                        scratch[got] = s;
                        got += 1;
                    }
                    Err(_) => break,
                }
            }
            core.input(&scratch[..got]);
        }
        if pb.as_ref().is_some_and(|p| p.error().is_some()) {
            error = pb.as_ref().and_then(|p| p.error()).map(|e| e.text);
            pb = None;
            next_try = Instant::now() + RETRY;
        }
        while let Ok(c) = rx.try_recv() {
            match c {
                Cmd::On(x) => core.set_on(x, pb.as_mut().map(|p| p as &mut dyn Sink)),
                Cmd::Volume(v) => {
                    volume = v.clamp(0.0, 1.0);
                    if let Some(p) = pb.as_mut() {
                        p.set_volume(volume);
                    }
                }
                Cmd::Device(d) => {
                    device = d;
                    pb = None;
                    next_try = Instant::now();
                }
                Cmd::ReplayLast(s) => {
                    core.replay_last(s, pb.as_mut().map(|p| p as &mut dyn Sink));
                    next_try = Instant::now();
                }
                Cmd::ReplayFromTime(t) => {
                    core.replay_from_time(t, pb.as_mut().map(|p| p as &mut dyn Sink));
                    next_try = Instant::now();
                }
                Cmd::SeekTime(t) => {
                    core.seek_time(t, pb.as_mut().map(|p| p as &mut dyn Sink));
                    next_try = Instant::now();
                }
                Cmd::TogglePause => core.toggle_pause(pb.as_mut().map(|p| p as &mut dyn Sink)),
                Cmd::Live => core.live(pb.as_mut().map(|p| p as &mut dyn Sink)),
                Cmd::Speed(x) => core.set_speed(x, pb.as_mut().map(|p| p as &mut dyn Sink)),
                Cmd::LoopLast(s) => {
                    core.loop_last(s, pb.as_mut().map(|p| p as &mut dyn Sink));
                    next_try = Instant::now();
                }
                Cmd::LoopFromTime(t) => {
                    core.loop_from_time(t, pb.as_mut().map(|p| p as &mut dyn Sink));
                    next_try = Instant::now();
                }
                Cmd::LoopEnd => core.loop_end(pb.as_mut().map(|p| p as &mut dyn Sink)),
                Cmd::Tone(station, target) => core.set_tone(station, target),
                Cmd::Farnsworth(on, plan) => {
                    core.set_farnsworth(on, plan, pb.as_mut().map(|p| p as &mut dyn Sink));
                }
                Cmd::Clip(reply, sel) => {
                    let _ = reply.send(core.clip(&sel));
                }
                Cmd::PlayClip(audio) => {
                    core.play_clip(audio, pb.as_mut().map(|p| p as &mut dyn Sink));
                    next_try = Instant::now();
                }
                Cmd::StopClip => core.stop_clip(pb.as_mut().map(|p| p as &mut dyn Sink)),
            }
        }
        // the output is opened when something is to be played
        if pb.is_none() && core.needs_output() && Instant::now() >= next_try {
            match Playback::new(device.as_deref()) {
                Ok(mut p) => {
                    p.set_volume(volume);
                    error = None;
                    pb = Some(p);
                }
                Err(e) => {
                    error = Some(e.to_string());
                    next_try = Instant::now() + RETRY;
                }
            }
        }
        core.pump(pb.as_mut().map(|p| p as &mut dyn Sink));
        if let Ok(mut v) = shared.lock() {
            *v = core.view(pb.as_ref().map(|p| p as &dyn Sink));
            v.error = error.clone();
        }
        std::thread::sleep(Duration::from_millis(POLL_MS));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An output that takes everything, plays it at once and records what it was given.
    #[derive(Default)]
    struct Mock {
        got: Vec<f32>,
        queued: f64,
        flushes: usize,
    }

    impl Sink for Mock {
        fn queued_s(&self) -> f64 {
            self.queued
        }
        fn push(&mut self, audio: &[f32]) -> usize {
            self.got.extend_from_slice(audio);
            audio.len()
        }
        fn flush(&mut self) {
            self.flushes += 1;
            self.queued = 0.0;
        }
    }

    fn ramp(from: usize, n: usize) -> Vec<f32> {
        (from..from + n).map(|i| i as f32).collect()
    }

    #[test]
    fn a_clip_is_cut_with_its_margin_and_leaves_the_buffer_alone() {
        let mut c = core8k(true);
        c.input(&ramp(0, 8000 * 20));
        let sel = Selection::new(5.0, 9.0, 600.0, 800.0);
        let (x, lead, len) = c.clip(&sel).unwrap();
        assert_eq!(len, 8000 * 4);
        assert_eq!(lead, 2400);
        assert_eq!(x.len(), 2400 + 32000 + 2400);
        assert!((x[lead] - (8000.0 * 5.0)).abs() < 1e-3);
        // asking again gives the same bits, and the live position did not move
        assert_eq!(c.clip(&sel).unwrap().0, x);
        assert_eq!(c.view(None).head_s, 20.0);
    }

    #[test]
    fn a_clip_does_not_depend_on_the_blocks_the_buffer_was_filled_with() {
        let all = ramp(0, 8000 * 12);
        let sel = Selection::new(3.0, 8.0, 600.0, 800.0);
        let mut a = core8k(true);
        a.input(&all);
        let mut b = core8k(true);
        for (i, blk) in all.chunks(777).enumerate() {
            b.input(blk);
            if i % 5 == 0 {
                b.pump(None);
            }
        }
        assert_eq!(a.clip(&sel).unwrap(), b.clip(&sel).unwrap());
    }

    #[test]
    fn a_clip_is_refused_when_it_is_not_there() {
        let mut c = Core::with_buffer(8000, true, ReplayBuffer::with_capacity(8000 * 10));
        c.input(&ramp(0, 8000 * 30));
        assert_eq!(
            c.clip(&Selection::new(5.0, 9.0, 600.0, 800.0)).unwrap_err(),
            Refusal::Expired
        );
        assert_eq!(
            c.clip(&Selection::new(25.0, 29.9, 600.0, 800.0))
                .map(|r| r.2)
                .unwrap(),
            39200
        );
        assert_eq!(
            c.clip(&Selection::new(29.9, 30.1, 600.0, 800.0))
                .unwrap_err(),
            Refusal::TooShort
        );
        assert_eq!(
            c.clip(&Selection::new(29.0, 31.0, 600.0, 800.0))
                .map(|r| r.2)
                .unwrap(),
            8000
        );
        assert_eq!(
            c.clip(&Selection::new(31.0, 33.0, 600.0, 800.0))
                .unwrap_err(),
            Refusal::NoSamples
        );
    }

    #[test]
    fn the_clip_plays_alone_and_the_live_sound_waits_for_it() {
        let mut c = core8k(true);
        c.input(&ramp(0, 8000));
        let mut m = Mock::default();
        c.play_clip(vec![0.5; 1000], Some(&mut m));
        assert!(c.view(None).clip_playing);
        c.input(&ramp(8000, 800));
        c.pump(Some(&mut m));
        assert_eq!(m.got, vec![0.5; 1000]);
        assert!(!c.view(None).clip_playing);
        c.pump(Some(&mut m));
        assert_eq!(
            m.got.len(),
            1000,
            "the live sound that came meanwhile was skipped"
        );
        c.stop_clip(Some(&mut m));
    }

    fn core8k(on: bool) -> Core {
        Core::with_buffer(8000, on, ReplayBuffer::with_capacity(8000 * 60))
    }

    #[test]
    fn the_tap_copies_what_the_engine_reads() {
        let (p, mut c) = rtrb::RingBuffer::<f32>::new(16);
        let (mut src, sink) = rtrb::RingBuffer::<f32>::new(16);
        for i in 0..5 {
            let _ = src.push(i as f32);
        }
        let mut tap = TapSource::new(Box::new(crate::source::RingSource(sink)), p);
        let mut buf = [0.0f32; 8];
        assert_eq!(tap.read(&mut buf), 5);
        assert!(!tap.is_finished());
        let mut copy = Vec::new();
        while let Ok(s) = c.pop() {
            copy.push(s);
        }
        assert_eq!(copy, vec![0.0, 1.0, 2.0, 3.0, 4.0]);
        // a full copy loses its samples, the engine's read is not hurt
        let (p2, _c2) = rtrb::RingBuffer::<f32>::new(2);
        let (mut src2, sink2) = rtrb::RingBuffer::<f32>::new(16);
        for i in 0..6 {
            let _ = src2.push(i as f32);
        }
        let mut tap2 = TapSource::new(Box::new(crate::source::RingSource(sink2)), p2);
        assert_eq!(tap2.read(&mut buf), 6);
        assert!((buf[5] - 5.0).abs() < 1e-9);
    }

    #[test]
    fn the_live_sound_goes_to_the_output_only_when_the_monitor_is_on() {
        let mut off = core8k(false);
        let mut mock = Mock::default();
        off.input(&ramp(0, 800));
        off.pump(Some(&mut mock));
        assert!(mock.got.is_empty());
        let mut on = core8k(true);
        on.input(&ramp(0, 800));
        on.pump(Some(&mut mock));
        assert_eq!(mock.got.len(), 800);
        assert_eq!(on.view(Some(&mock)).lag_s, 0.0);
        // the live sound is not delayed by the core: what comes is pushed at once, in order
        on.input(&ramp(800, 100));
        on.pump(Some(&mut mock));
        assert_eq!(mock.got.len(), 900);
        assert!((mock.got[899] - 899.0).abs() < 1e-6);
    }

    #[test]
    fn a_replay_mutes_the_live_sound_and_ends_in_it() {
        let mut core = core8k(true);
        let mut mock = Mock::default();
        core.input(&ramp(0, 8000));
        core.pump(Some(&mut mock));
        mock.got.clear();
        // replay the last second while new sound arrives
        core.replay_last(1.0, Some(&mut mock));
        assert_eq!(core.view(Some(&mock)).mode, Mode::Replay);
        core.input(&ramp(8000, 4000));
        // the output takes up to 0.25 s ahead at a time; the replay is played from 0
        for _ in 0..40 {
            core.pump(Some(&mut mock));
            mock.queued = 0.0; // the device has played it
        }
        // the replayed second came first, in order, then the sound that arrived meanwhile (the replay ran up to the live sound)
        assert!((mock.got[0] - 0.0).abs() < 1e-6, "{}", mock.got[0]);
        assert!((mock.got[7999] - 7999.0).abs() < 1e-6);
        assert!((mock.got[8000] - 8000.0).abs() < 1e-6);
        assert_eq!(mock.got.len(), 12000);
        assert_eq!(core.view(Some(&mock)).mode, Mode::Live);
        // while it replayed, the newest sound was not played ahead of the past: the order of the samples is the order of time
        assert!(mock.got.windows(2).all(|w| w[1] > w[0]));
    }

    #[test]
    fn a_pause_stops_the_output_and_goes_on_from_the_same_place_with_the_lag_shown() {
        let mut core = core8k(true);
        let mut mock = Mock::default();
        core.input(&ramp(0, 8000));
        core.pump(Some(&mut mock));
        core.pause(Some(&mut mock));
        assert_eq!(core.view(Some(&mock)).mode, Mode::Paused);
        let played = mock.got.len();
        // 12 s of sound arrive during the pause
        for k in 0..12 {
            core.input(&ramp(8000 + k * 8000, 8000));
            core.pump(Some(&mut mock));
        }
        assert_eq!(mock.got.len(), played, "nothing plays during a pause");
        let v = core.view(Some(&mock));
        assert!((v.lag_s - 12.0).abs() < 0.01, "{}", v.lag_s);
        assert!(v.heard_s.is_some_and(|t| (t - 1.0).abs() < 0.01));
        core.toggle_pause(Some(&mut mock));
        assert_eq!(core.view(Some(&mock)).mode, Mode::Replay);
        core.pump(Some(&mut mock));
        // it goes on with the sample after the last one heard, the lag stays (no catch-up before the time stretch)
        assert!((mock.got[played] - 8000.0).abs() < 1e-6);
        assert!(core.view(Some(&mock)).lag_s > 10.0);
        // "Live" jumps to the head
        core.live(Some(&mut mock));
        assert_eq!(core.view(Some(&mock)).lag_s, 0.0);
    }

    #[test]
    fn a_replay_works_with_the_monitor_off_and_without_an_output_it_waits() {
        let mut core = core8k(false);
        let mut mock = Mock::default();
        core.input(&ramp(0, 16000));
        core.pump(Some(&mut mock));
        assert!(mock.got.is_empty());
        assert!(!core.needs_output());
        core.replay_last(1.0, Some(&mut mock));
        assert!(core.needs_output());
        // no output: the replay stands where it was
        core.pump(None);
        assert_eq!(core.view(None).mode, Mode::Replay);
        core.pump(Some(&mut mock));
        assert!(!mock.got.is_empty());
    }

    #[test]
    fn a_replay_from_a_time_starts_before_the_word() {
        let mut core = core8k(true);
        let mut mock = Mock::default();
        core.input(&ramp(0, 8000 * 5));
        core.replay_from_time(3.0, Some(&mut mock));
        core.pump(Some(&mut mock));
        assert!(
            (mock.got[0] - (2.6 * 8000.0)).abs() < 1.0,
            "{}",
            mock.got[0]
        );
    }

    #[test]
    fn a_seek_to_a_time_starts_exactly_there() {
        // F4 of T49.15: the position of the sound after a click on the trace is within 0,1 s of the clicked time
        let mut core = core8k(true);
        let mut mock = Mock::default();
        core.input(&ramp(0, 8000 * 20));
        for t in [0.0, 0.5, 3.0, 7.37, 12.9, 19.0] {
            core.seek_time(t, Some(&mut mock));
            let heard = core.view(Some(&mock)).heard_s.unwrap();
            assert!((heard - t).abs() <= 0.1, "{t}: {heard}");
            core.pump(Some(&mut mock));
            assert!(
                (f64::from(mock.got[0]) - t * 8000.0).abs() < 1.0,
                "{t}: {}",
                mock.got[0]
            );
            mock.got.clear();
        }
    }

    /// A tone of 600 Hz that is on for the first half of every second and off for the second half.
    fn pulses(n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| {
                if (i / 4000) % 2 == 0 {
                    (0.5 * (2.0 * std::f64::consts::PI * 600.0 * i as f64 / 8000.0).sin()) as f32
                } else {
                    0.0
                }
            })
            .collect()
    }

    /// Pumps `steps` times; the device plays `per_step` samples of its queue after each.
    fn play(core: &mut Core, mock: &mut Mock, steps: usize, per_step: f64) {
        for _ in 0..steps {
            core.pump(Some(mock));
            mock.queued = (mock.queued - per_step / 8000.0).max(0.0);
        }
    }

    #[test]
    fn a_slow_replay_is_longer_and_the_heard_place_moves_at_the_speed() {
        let mut core = core8k(true);
        let mut mock = Mock::default();
        core.input(&pulses(8000 * 20));
        core.set_speed(0.5, Some(&mut mock));
        assert_eq!(core.speed(), 0.5);
        core.replay_last(10.0, Some(&mut mock));
        let start = core.view(Some(&mock)).heard_s.unwrap_or(0.0);
        assert!((start - 10.0).abs() < 0.01, "{start}");
        let n0 = mock.got.len();
        // the device plays 0.1 s per pump; the output is made 0.25 s ahead
        play(&mut core, &mut mock, 60, 800.0);
        let played = (mock.got.len() - n0) as f64 / 8000.0;
        let v = core.view(Some(&mock));
        let moved = v.heard_s.unwrap_or(0.0) - start;
        // half speed: the sound heard advanced half as far as the time that was played (what waits in the output is not heard yet)
        assert!(played > 5.0, "{played}");
        assert!(
            (moved - (played - mock.queued) * 0.5).abs() < 0.1,
            "moved {moved} played {played}"
        );
        assert_eq!(v.mode, Mode::Replay);
        // no new sound arrives here, so the lag shrinks by the sound that was heard (half a second per second played)
        assert!((v.lag_s - (10.0 - moved)).abs() < 0.01, "{}", v.lag_s);
    }

    #[test]
    fn changing_the_speed_during_a_replay_goes_on_from_the_sound_that_is_heard() {
        let mut core = core8k(true);
        let mut mock = Mock::default();
        let sound = pulses(8000 * 20);
        core.input(&sound);
        core.set_speed(0.5, Some(&mut mock));
        core.replay_last(10.0, Some(&mut mock));
        play(&mut core, &mut mock, 30, 800.0);
        let before = core.view(Some(&mock)).heard_s.unwrap_or(0.0);
        core.set_speed(1.0, Some(&mut mock));
        let after = core.view(Some(&mock)).heard_s.unwrap_or(0.0);
        assert!((before - after).abs() < 0.02, "{before} {after}");
        assert_eq!(core.view(Some(&mock)).mode, Mode::Replay);
        // at full speed again nothing is stretched: the samples come as they are in the buffer
        mock.got.clear();
        core.pump(Some(&mut mock));
        assert!(!mock.got.is_empty());
        let i = (after * 8000.0) as usize;
        assert!((mock.got[0] - sound[i]).abs() < 1e-6);
    }

    #[test]
    fn a_pause_in_a_slow_replay_keeps_the_heard_place_and_resumes_from_it() {
        let mut core = core8k(true);
        let mut mock = Mock::default();
        core.input(&pulses(8000 * 20));
        core.set_speed(0.35, Some(&mut mock));
        core.replay_last(10.0, Some(&mut mock));
        play(&mut core, &mut mock, 25, 800.0);
        let heard = core.view(Some(&mock)).heard_s.unwrap_or(0.0);
        core.pause(Some(&mut mock));
        let paused = core.view(Some(&mock));
        assert_eq!(paused.mode, Mode::Paused);
        assert!((paused.heard_s.unwrap_or(0.0) - heard).abs() < 0.02);
        let n = mock.got.len();
        play(&mut core, &mut mock, 10, 800.0);
        assert_eq!(mock.got.len(), n, "nothing plays during a pause");
        core.resume();
        play(&mut core, &mut mock, 3, 800.0);
        let again = core.view(Some(&mock)).heard_s.unwrap_or(0.0);
        assert!(
            again >= heard - 0.02 && again < heard + 1.0,
            "{heard} {again}"
        );
        // "Live" ends it and nothing of the stretched sound is left
        core.live(Some(&mut mock));
        assert_eq!(core.view(Some(&mock)).lag_s, 0.0);
    }

    /// A tone of `f` Hz.
    fn tone_of(f: f64, n: usize) -> Vec<f32> {
        cw_testkit::tone(f, 0.5, n)
    }

    #[test]
    fn the_own_tone_plays_a_station_at_the_chosen_pitch_live_and_in_a_replay() {
        let mut core = core8k(true);
        let mut mock = Mock::default();
        core.set_tone(Some(1000.0), Some(600.0));
        core.input(&tone_of(1000.0, 8000 * 6));
        core.pump(Some(&mut mock));
        assert_eq!(mock.got.len(), 8000 * 6, "every sample is played, shifted");
        let f = cw_testkit::peak_freq(&mock.got[8000 * 2..8000 * 3]);
        assert!((f - 600.0).abs() < 2.0, "live {f} Hz");
        // a replay at full speed is shifted too, and so is a slow one
        for speed in [1.0f32, 0.5] {
            core.set_speed(speed, Some(&mut mock));
            mock.got.clear();
            core.replay_last(5.0, Some(&mut mock));
            play(&mut core, &mut mock, 100, 800.0);
            assert!(mock.got.len() > 8000 * 2);
            let f = cw_testkit::peak_freq(&mock.got[8000..8000 * 2]);
            assert!((f - 600.0).abs() < 3.0, "speed {speed}: {f} Hz");
        }
        // off: the sound as it is (the station at its own tone)
        core.live(Some(&mut mock));
        core.set_tone(Some(1000.0), None);
        mock.got.clear();
        core.input(&tone_of(1000.0, 8000));
        core.pump(Some(&mut mock));
        assert!((cw_testkit::peak_freq(&mock.got) - 1000.0).abs() < 2.0);
    }

    #[test]
    fn what_the_output_did_not_take_of_the_shifted_sound_is_not_lost_nor_counted_as_heard() {
        // an output that takes at most 100 samples at a time
        #[derive(Default)]
        struct Slow {
            got: Vec<f32>,
        }
        impl Sink for Slow {
            fn queued_s(&self) -> f64 {
                0.0
            }
            fn push(&mut self, audio: &[f32]) -> usize {
                let n = audio.len().min(100);
                self.got.extend_from_slice(&audio[..n]);
                n
            }
            fn flush(&mut self) {}
        }
        let run = || {
            let mut core = core8k(true);
            let mut slow = Slow::default();
            core.set_tone(Some(900.0), Some(600.0));
            core.input(&tone_of(900.0, 4000));
            for _ in 0..4000 {
                core.pump(Some(&mut slow));
            }
            slow.got
        };
        let a = run();
        assert_eq!(a.len(), 4000);
        // the same sound given with a sink that takes everything at once is the same bit for bit
        let mut core = core8k(true);
        let mut mock = Mock::default();
        core.set_tone(Some(900.0), Some(600.0));
        core.input(&tone_of(900.0, 4000));
        core.pump(Some(&mut mock));
        assert_eq!(a, mock.got);
    }

    #[test]
    fn shifted_sound_the_output_did_not_take_is_played_first_when_the_tone_is_switched_off() {
        // an output that takes at most 100 samples at a time
        #[derive(Default)]
        struct Slow {
            got: usize,
        }
        impl Sink for Slow {
            fn queued_s(&self) -> f64 {
                0.0
            }
            fn push(&mut self, audio: &[f32]) -> usize {
                let n = audio.len().min(100);
                self.got += n;
                n
            }
            fn flush(&mut self) {}
        }
        let mut core = core8k(true);
        let mut slow = Slow::default();
        core.input(&tone_of(900.0, 8000 * 4));
        core.replay_last(2.0, Some(&mut slow));
        core.set_tone(Some(900.0), Some(600.0));
        core.pump(Some(&mut slow));
        assert!(!core.pending.is_empty());
        // the tone off in the middle of a replay at full speed: what waits is not kept back (nor counted as not heard for ever)
        core.set_tone(Some(900.0), None);
        for _ in 0..40 {
            core.pump(Some(&mut slow));
        }
        assert!(core.pending.is_empty());
        assert!(slow.got >= 41 * 100, "every pump played: {}", slow.got);
    }

    #[test]
    fn a_loop_plays_its_fragment_again_with_a_fade_at_the_join_and_ends_in_the_live_sound() {
        let mut core = core8k(true);
        let mut mock = Mock::default();
        core.input(&tone_of(600.0, 8000 * 12));
        core.pump(Some(&mut mock));
        mock.got.clear();
        // a fragment shorter than half a second is refused and the live sound goes on
        assert!(!core.loop_last(0.3, Some(&mut mock)));
        assert_eq!(core.view(Some(&mock)).mode, Mode::Live);
        assert!(core.loop_last(2.0, Some(&mut mock)));
        let v = core.view(Some(&mock));
        assert!(v.looping && v.mode == Mode::Replay);
        // 7 s of output are 3.5 passes of the 2 s fragment (the device plays what it is given)
        play(&mut core, &mut mock, 90, 800.0);
        assert!(mock.got.len() >= 8000 * 5, "{}", mock.got.len());
        let max = |a: &[f32]| a.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        // the joins at 16000, 32000, ... are silent, the middle is not
        for k in 1..3 {
            let at = 16_000 * k;
            assert!(max(&mock.got[at - 8..at + 8]) < 0.05, "join {k}");
            assert!(max(&mock.got[at + 3000..at + 3100]) > 0.3);
        }
        // the fade is short: a tenth of a second from the join is whole
        assert!(max(&mock.got[16_000 + 800..16_000 + 900]) > 0.3);
        // the heard place stays in the fragment (10..12 s of the stream), whatever waits in the output
        for _ in 0..40 {
            core.pump(Some(&mut mock));
            mock.queued = 0.1;
            let h = core.view(Some(&mock)).heard_s.unwrap_or(0.0);
            assert!((9.99..=12.0).contains(&h), "{h}");
        }
        // new sound arrives meanwhile: the loop does not move and does not catch up with the live sound
        core.input(&tone_of(600.0, 8000 * 5));
        play(&mut core, &mut mock, 30, 800.0);
        assert!(core.view(Some(&mock)).looping);
        // a pause keeps the loop, resuming plays it again
        core.pause(Some(&mut mock));
        assert!(core.view(Some(&mock)).looping && core.view(Some(&mock)).mode == Mode::Paused);
        core.resume();
        play(&mut core, &mut mock, 3, 800.0);
        assert!(core.view(Some(&mock)).looping);
        // "Live" (and the end of the loop) is the live sound, with no lag
        core.loop_end(Some(&mut mock));
        let v = core.view(Some(&mock));
        assert!(!v.looping && v.mode == Mode::Live && v.lag_s == 0.0);
    }

    #[test]
    fn a_loop_keeps_its_fragment_at_a_slow_speed_and_when_the_speed_changes() {
        let mut core = core8k(true);
        let mut mock = Mock::default();
        core.input(&pulses(8000 * 14));
        core.set_speed(0.5, Some(&mut mock));
        assert!(core.loop_last(3.0, Some(&mut mock)));
        // 12 s of output at half speed: 6 s of the sound, 2 passes of the fragment of 3 s
        for _ in 0..120 {
            core.pump(Some(&mut mock));
            mock.queued = (mock.queued - 800.0 / 8000.0).max(0.0);
            let h = core.view(Some(&mock)).heard_s.unwrap_or(0.0);
            assert!((10.99..=14.0).contains(&h), "{h}");
        }
        assert!(mock.got.len() > 8000 * 8, "{}", mock.got.len());
        assert!(core.view(Some(&mock)).looping);
        // a change of the speed goes on from the sound that is heard, still in the loop
        let before = core.view(Some(&mock)).heard_s.unwrap_or(0.0);
        core.set_speed(1.0, Some(&mut mock));
        let v = core.view(Some(&mock));
        assert!(v.looping && (v.heard_s.unwrap_or(0.0) - before).abs() < 0.05);
        play(&mut core, &mut mock, 80, 800.0);
        let h = core.view(Some(&mock)).heard_s.unwrap_or(0.0);
        assert!(
            core.view(Some(&mock)).looping && (10.99..=14.0).contains(&h),
            "{h}"
        );
    }

    #[test]
    fn a_loop_from_a_word_starts_before_it_and_a_new_replay_ends_it() {
        let mut core = core8k(true);
        let mut mock = Mock::default();
        core.input(&tone_of(600.0, 8000 * 10));
        assert!(core.loop_from_time(7.0, Some(&mut mock)));
        core.pump(Some(&mut mock));
        assert!(core.view(Some(&mock)).looping);
        // starts WORD_LEAD_S before the word: 6.6 s
        let heard = core.view(Some(&mock)).heard_s.unwrap_or(0.0);
        assert!((6.5..=7.2).contains(&heard), "{heard}");
        core.replay_last(2.0, Some(&mut mock));
        assert!(
            !core.view(Some(&mock)).looping,
            "a new replay is not a loop"
        );
    }

    /// Ten gaps of 3200 samples, one a second, each made 3200 samples longer.
    fn gaps_of_a_second() -> Vec<Gap> {
        (0..9u64)
            .map(|k| Gap {
                start: 8000 * k + 4400,
                end: 8000 * k + 7600,
                extra: 3200,
            })
            .collect()
    }

    #[test]
    fn farnsworth_makes_the_gaps_of_a_replay_longer_and_keeps_the_sound_between() {
        let mut core = core8k(true);
        let mut mock = Mock::default();
        let sound = ramp(0, 8000 * 10);
        core.input(&sound);
        core.set_farnsworth(true, gaps_of_a_second(), Some(&mut mock));
        core.replay_last(10.0, Some(&mut mock));
        play(&mut core, &mut mock, 400, 800.0);
        // all of the sound was played, with the 9 gaps longer by 3200 samples each
        assert_eq!(mock.got.len(), 80000 + 9 * 3200);
        // the sound before the first gap and between the gaps is as it was
        assert_eq!(&mock.got[..4400], &sound[..4400]);
        let off = 3200;
        assert_eq!(
            &mock.got[7600 + off..8000 + 4400 + off],
            &sound[7600..12400]
        );
        assert_eq!(core.view(Some(&mock)).mode, Mode::Live);
    }

    #[test]
    fn farnsworth_keeps_the_heard_place_standing_in_the_added_sound() {
        let mut core = core8k(true);
        let mut mock = Mock::default();
        core.input(&ramp(0, 8000 * 10));
        core.set_farnsworth(true, gaps_of_a_second(), Some(&mut mock));
        core.replay_last(10.0, Some(&mut mock));
        // plays until the output has given out 3000 samples of the first gap's new length (4400 + 3000 = 7400)
        while mock.got.len() < 7400 {
            play(&mut core, &mut mock, 1, 800.0);
        }
        mock.queued = 0.0;
        let heard = core.view(Some(&mock)).heard_s.unwrap_or(0.0) * 8000.0;
        // 4400 is before the gap; the new gap is 6400 long, so after 3000 samples of it the heard place is at its middle at most
        assert!((4400.0..=6000.5).contains(&heard), "{heard}");
    }

    #[test]
    fn farnsworth_does_not_touch_the_live_sound_and_off_is_the_plain_replay() {
        let mut core = core8k(true);
        let mut mock = Mock::default();
        core.set_farnsworth(true, gaps_of_a_second(), Some(&mut mock));
        let sound = ramp(0, 8000 * 3);
        core.input(&sound);
        core.pump(Some(&mut mock));
        assert!(!mock.got.is_empty());
        assert!(mock.got.iter().zip(&sound).all(|(a, b)| a == b));
        // off again: a replay is the sound as it was
        core.set_farnsworth(false, Vec::new(), Some(&mut mock));
        mock.got.clear();
        core.replay_last(3.0, Some(&mut mock));
        play(&mut core, &mut mock, 100, 800.0);
        assert_eq!(&mock.got[..], &sound[..mock.got.len()]);
    }

    #[test]
    fn farnsworth_with_a_slow_replay_is_slow_after_the_gaps() {
        let mut core = core8k(true);
        let mut mock = Mock::default();
        core.input(&pulses(8000 * 10));
        core.set_speed(0.5, Some(&mut mock));
        core.set_farnsworth(true, gaps_of_a_second(), Some(&mut mock));
        core.replay_last(10.0, Some(&mut mock));
        play(&mut core, &mut mock, 1500, 800.0);
        // twice as long as the sound with its gaps, within what the stretcher adds at the end
        let want = 2.0 * (80000.0 + 9.0 * 3200.0);
        assert!(
            (mock.got.len() as f64 - want).abs() < 0.03 * want,
            "{} {want}",
            mock.got.len()
        );
    }
}
