//! An audio source that plays a vector of samples, optionally at real-time speed, with a pause and a seek (T55.6).

use crate::worker::AudioSource;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

/// "No seek asked" in [`FileShared::seek`].
const NO_SEEK: u64 = u64::MAX;

/// What the window and the source share: the pause, the place asked for and the place reached.
struct FileShared {
    paused: AtomicBool,
    seek: AtomicU64,
    pos: AtomicU64,
    /// A seek was asked for, or the file began past its start: the place in the file is no longer the time the engine has run.
    jumped: AtomicBool,
    total: u64,
    rate: u32,
}

/// The remote control of a [`FileSource`]: pause and resume, jump to a frame or by some seconds, and where the file is. Cheap to
/// clone; every copy controls the same source.
#[derive(Clone)]
pub struct FileControl(Arc<FileShared>);

impl FileControl {
    /// Pauses (`true`) or resumes (`false`) the source: a paused source hands out nothing and the clock does not run, so the
    /// engine sees the same samples as without the pause, only later.
    pub fn pause(&self, on: bool) {
        self.0.paused.store(on, Ordering::SeqCst);
    }

    /// True while the source is paused.
    pub fn is_paused(&self) -> bool {
        self.0.paused.load(Ordering::SeqCst)
    }

    /// Asks for the source to go on from `frame` (past the end it goes to the end). The engine is told of the jump
    /// (`AudioSource::take_discontinuity`) and starts a new decoder there.
    pub fn seek_to(&self, frame: u64) {
        self.0.jumped.store(true, Ordering::SeqCst);
        self.0.seek.store(frame.min(self.0.total), Ordering::SeqCst);
    }

    /// [`FileControl::seek_to`] by `delta_s` seconds from where the file is (or from the place asked for and not yet reached),
    /// not before the start.
    pub fn seek_by(&self, delta_s: f64) {
        let asked = self.0.seek.load(Ordering::SeqCst);
        let from = if asked == NO_SEEK {
            self.0.pos.load(Ordering::SeqCst)
        } else {
            asked
        };
        let to = (from as f64 + delta_s * f64::from(self.0.rate)).max(0.0);
        self.seek_to(to as u64);
    }

    /// True when the place in the file differs from the time the engine has run: the file began past its start or was seeked.
    pub fn jumped(&self) -> bool {
        self.0.jumped.load(Ordering::SeqCst)
    }

    /// Where the file is, frames from its start (the place asked for by a seek counts as reached).
    pub fn position_frames(&self) -> u64 {
        match self.0.seek.load(Ordering::SeqCst) {
            NO_SEEK => self.0.pos.load(Ordering::SeqCst),
            asked => asked,
        }
    }

    /// Where the file is, seconds from its start.
    pub fn position_s(&self) -> f64 {
        self.position_frames() as f64 / f64::from(self.0.rate)
    }

    /// Length of the file, frames.
    pub fn total_frames(&self) -> u64 {
        self.0.total
    }

    /// Length of the file, seconds.
    pub fn duration_s(&self) -> f64 {
        self.0.total as f64 / f64::from(self.0.rate)
    }

    /// True when the file has been played to its end.
    pub fn at_end(&self) -> bool {
        self.position_frames() >= self.0.total
    }
}

/// Samples from memory (a decoded WAV file).
pub struct FileSource {
    samples: Vec<f32>,
    pos: usize,
    realtime: bool,
    /// The clock of the real-time pace: the moment of the first `read` after the start, a resume or a seek, and the place the file
    /// was at then. Loading time before playback does not count.
    anchor: Option<(Instant, usize)>,
    sample_rate: u32,
    shared: Arc<FileShared>,
    /// A seek was applied and the engine has not been told yet.
    jumped: bool,
}

impl FileSource {
    /// `realtime = true` hands out samples at the pace of the clock, which starts
    /// with the first `read`; `false` hands out everything at once.
    pub fn new(samples: Vec<f32>, sample_rate: u32, realtime: bool) -> Self {
        Self::with_control(samples, sample_rate, realtime, 0).0
    }

    /// [`FileSource::new`] that starts at frame `start` and comes with its [`FileControl`].
    pub fn with_control(
        samples: Vec<f32>,
        sample_rate: u32,
        realtime: bool,
        start: usize,
    ) -> (Self, FileControl) {
        let pos = start.min(samples.len());
        let shared = Arc::new(FileShared {
            paused: AtomicBool::new(false),
            seek: AtomicU64::new(NO_SEEK),
            pos: AtomicU64::new(pos as u64),
            jumped: AtomicBool::new(pos > 0),
            total: samples.len() as u64,
            rate: sample_rate.max(1),
        });
        let control = FileControl(Arc::clone(&shared));
        (
            FileSource {
                samples,
                pos,
                realtime,
                anchor: None,
                sample_rate: sample_rate.max(1),
                shared,
                jumped: false,
            },
            control,
        )
    }
}

impl AudioSource for FileSource {
    fn read(&mut self, buf: &mut [f32]) -> usize {
        let asked = self.shared.seek.swap(NO_SEEK, Ordering::SeqCst);
        if asked != NO_SEEK {
            // the jump itself hands out nothing: the engine is told first, then the audio from the new place comes
            self.pos = (asked as usize).min(self.samples.len());
            self.shared.pos.store(self.pos as u64, Ordering::SeqCst);
            self.anchor = None;
            self.jumped = true;
            return 0;
        }
        if self.shared.paused.load(Ordering::SeqCst) {
            // the clock starts again from here when it is resumed
            self.anchor = None;
            return 0;
        }
        let mut available = self.samples.len() - self.pos;
        if self.realtime {
            let (started, from) = *self
                .anchor
                .get_or_insert_with(|| (Instant::now(), self.pos));
            let due =
                from + (started.elapsed().as_secs_f64() * f64::from(self.sample_rate)) as usize;
            available = available.min(due.saturating_sub(self.pos));
        }
        let n = available.min(buf.len());
        buf[..n].copy_from_slice(&self.samples[self.pos..self.pos + n]);
        self.pos += n;
        self.shared.pos.store(self.pos as u64, Ordering::SeqCst);
        n
    }

    fn is_finished(&self) -> bool {
        self.pos >= self.samples.len()
    }

    fn take_discontinuity(&mut self) -> bool {
        std::mem::take(&mut self.jumped)
    }

    fn take_hole(&mut self) -> Option<f64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn fast_source_gives_everything_and_finishes() {
        let data: Vec<f32> = (0..10_000).map(|i| i as f32).collect();
        let mut s = FileSource::new(data.clone(), 8000, false);
        let mut buf = vec![0.0f32; 4096];
        let mut got = Vec::new();
        while !s.is_finished() {
            let n = s.read(&mut buf);
            got.extend_from_slice(&buf[..n]);
        }
        assert_eq!(got, data);
        assert_eq!(s.read(&mut buf), 0);
    }

    #[test]
    fn realtime_source_follows_the_clock() {
        let mut s = FileSource::new(vec![0.0; 80_000], 8000, true);
        let mut buf = vec![0.0f32; 4096];
        // the first read starts the clock (and hands out nothing yet)
        assert_eq!(s.read(&mut buf), 0);
        let t0 = Instant::now();
        std::thread::sleep(Duration::from_millis(100));
        let mut n = 0;
        loop {
            let k = s.read(&mut buf);
            if k == 0 {
                break;
            }
            n += k;
        }
        // 100 ms at 8 kHz = 800 samples, +-30 %; the bound follows the measured time,
        // because a loaded machine may sleep longer than asked
        let elapsed = t0.elapsed().as_secs_f64();
        let want = elapsed * 8000.0;
        assert!(
            n as f64 >= 560.0 && (n as f64) <= want * 1.05 + 8.0,
            "{n} vs {want}"
        );
        assert!(!s.is_finished());
    }

    #[test]
    fn pause_holds_the_samples_and_seek_jumps() {
        let data: Vec<f32> = (0..8000).map(|i| i as f32).collect();
        let (mut s, ctl) = FileSource::with_control(data, 8000, false, 100);
        let mut buf = vec![0.0f32; 50];
        assert_eq!(ctl.position_frames(), 100);
        assert_eq!(s.read(&mut buf), 50);
        assert!(
            (buf[0] - 100.0).abs() < 1e-6,
            "starts at the frame asked for"
        );
        assert!(!s.take_discontinuity());
        // a pause hands out nothing and is not the end; the resume goes on where it was
        ctl.pause(true);
        assert!(ctl.is_paused());
        assert_eq!(s.read(&mut buf), 0);
        assert!(!s.is_finished());
        ctl.pause(false);
        assert_eq!(s.read(&mut buf), 50);
        assert!((buf[0] - 150.0).abs() < 1e-6);
        // a seek: the read that applies it gives nothing and reports the jump once; the next read is from the new place
        ctl.seek_to(4000);
        assert_eq!(ctl.position_frames(), 4000);
        assert_eq!(s.read(&mut buf), 0);
        assert!(s.take_discontinuity());
        assert!(!s.take_discontinuity());
        assert_eq!(s.read(&mut buf), 50);
        assert!((buf[0] - 4000.0).abs() < 1e-6);
        // by seconds: forwards, backwards, never before the start or past the end
        ctl.seek_by(-0.25); // 2000 frames back from 4050
        assert_eq!(ctl.position_frames(), 2050);
        ctl.seek_by(-100.0);
        assert_eq!(ctl.position_frames(), 0);
        ctl.seek_by(100.0);
        assert_eq!(ctl.position_frames(), 8000);
        assert!(ctl.at_end());
        assert!(ctl.jumped());
        assert!((ctl.duration_s() - 1.0).abs() < 1e-9);
        assert_eq!(s.read(&mut buf), 0);
        assert!(s.is_finished(), "a seek to the end finishes the file");
    }

    #[test]
    fn a_pause_does_not_count_for_the_clock() {
        let (mut s, ctl) = FileSource::with_control(vec![0.0; 80_000], 8000, true, 0);
        let mut buf = vec![0.0f32; 4096];
        assert_eq!(s.read(&mut buf), 0);
        ctl.pause(true);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(s.read(&mut buf), 0);
        ctl.pause(false);
        // the time of the pause is not due: right after the resume little is handed out (not 150 ms = 1200 samples)
        assert_eq!(s.read(&mut buf), 0);
        let n = s.read(&mut buf);
        assert!(n < 400, "{n}");
    }

    #[test]
    fn empty_source_is_finished_at_once() {
        let s = FileSource::new(Vec::new(), 8000, true);
        assert!(s.is_finished());
    }
}
