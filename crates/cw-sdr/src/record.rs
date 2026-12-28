//! Recording of the raw IQ stream of a running receiver to files (T44.10): a tee in the audio source hands copies of the frames to a
//! writer thread (a slow disk never stalls the audio), which writes WAV files in the layout of `pcmrecord` with the `.xattr` file
//! (`IqWriter`). A retune of the centre closes the file and opens the next one, because a file has one centre; a known loss of
//! frames is written as zeros, so the length of the file stays the time of the stream.

use crate::Frame;
use cw_iq::iqfile::{IqHeader, IqWriter, SampleFormat};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// Largest run of zeros written for one loss (frames of the stream): a longer loss is not padded.
const MAX_PAD_S: u64 = 5;
/// Pieces the queue to the writer thread holds.
const QUEUE: usize = 256;

/// Names the files: `(unix seconds of the first frame, centre Hz) -> file name` (the directory is [`RecorderConfig::dir`]).
pub type NameFn = Box<dyn Fn(f64, f64) -> String + Send>;

/// What to record and where.
pub struct RecorderConfig {
    /// The directory of the files (made when missing).
    pub dir: PathBuf,
    /// Frames per second of the stream.
    pub sample_rate: u32,
    /// The centre of the stream now (Hz).
    pub center_hz: f64,
    /// Unix seconds of the first frame, when the clock is known.
    pub start_unix: Option<f64>,
    /// File names.
    pub name: NameFn,
    /// Extra lines of the `.xattr` file (the source of the stream, the device).
    pub xattr: BTreeMap<String, String>,
}

enum Msg {
    Frames(Vec<Frame>),
    Zeros(u64),
    Centre { center_hz: f64, unix: Option<f64> },
}

/// What a display shows of a recording.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecorderState {
    /// Frames written so far, all files.
    pub frames: u64,
    /// Files opened so far.
    pub files: u32,
    /// The file being written (or the last one).
    pub file: Option<PathBuf>,
    /// Frames the writer could not take in time (the queue was full) and so are missing from the files.
    pub dropped: u64,
    /// Why the recording stopped on its own (a write error, a full disk); empty while it runs.
    pub error: String,
}

struct Shared {
    state: Mutex<RecorderState>,
    dropped: AtomicU64,
    failed: AtomicBool,
}

/// The writer side of a recording, held by the audio source. Dropping it ends the recording and closes the file.
pub struct Recorder {
    tx: Option<SyncSender<Msg>>,
    shared: Arc<Shared>,
    join: Option<JoinHandle<()>>,
    rate: u32,
    center: std::cell::Cell<f64>,
}

/// A cloneable view of a recording for a display.
#[derive(Clone)]
pub struct RecorderView(Arc<Shared>);

impl RecorderView {
    /// The state of the recording now.
    pub fn state(&self) -> RecorderState {
        let mut s = self
            .0
            .state
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|p| p.into_inner().clone());
        s.dropped = self.0.dropped.load(Ordering::Relaxed);
        s
    }
}

fn open(
    cfg: &RecorderConfig,
    center_hz: f64,
    unix: Option<f64>,
    shared: &Shared,
) -> Result<IqWriter, String> {
    std::fs::create_dir_all(&cfg.dir).map_err(|e| format!("{}: {e}", cfg.dir.display()))?;
    let path = cfg.dir.join((cfg.name)(unix.unwrap_or(0.0), center_hz));
    let hdr = IqHeader {
        sample_rate: cfg.sample_rate,
        format: SampleFormat::F32,
        center_hz: Some(center_hz),
        start_unix: unix,
    };
    let w = IqWriter::create(&path, &hdr, cfg.xattr.clone())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if let Ok(mut s) = shared.state.lock() {
        s.files += 1;
        s.file = Some(path);
    }
    Ok(w)
}

impl Recorder {
    /// Starts the writer thread and opens the first file; an error is the text of the failure.
    pub fn start(cfg: RecorderConfig) -> Result<(Recorder, RecorderView), String> {
        let shared = Arc::new(Shared {
            state: Mutex::new(RecorderState::default()),
            dropped: AtomicU64::new(0),
            failed: AtomicBool::new(false),
        });
        let first = open(&cfg, cfg.center_hz, cfg.start_unix, &shared)?;
        let (tx, rx) = sync_channel::<Msg>(QUEUE);
        let sh = Arc::clone(&shared);
        let rate = cfg.sample_rate;
        let center = cfg.center_hz;
        let join = std::thread::Builder::new()
            .name("cw-iq-record".into())
            .spawn(move || {
                let mut w = Some(first);
                let fail = |e: String| {
                    if let Ok(mut s) = sh.state.lock() {
                        s.error = e;
                    }
                    sh.failed.store(true, Ordering::Relaxed);
                };
                let close = |w: &mut Option<IqWriter>| -> Result<(), String> {
                    match w.take() {
                        Some(x) => x.finish().map(|_| ()).map_err(|e| e.to_string()),
                        None => Ok(()),
                    }
                };
                let write = |w: &mut Option<IqWriter>, f: &[Frame]| -> Result<(), String> {
                    if let Some(x) = w {
                        x.write(f).map_err(|e| e.to_string())?;
                        if let Ok(mut s) = sh.state.lock() {
                            s.frames += f.len() as u64;
                        }
                    }
                    Ok(())
                };
                while let Ok(m) = rx.recv() {
                    if sh.failed.load(Ordering::Relaxed) {
                        continue;
                    }
                    let r = match m {
                        Msg::Frames(f) => write(&mut w, &f),
                        Msg::Zeros(n) => {
                            let z = vec![(0.0f32, 0.0f32); n.min(1 << 16) as usize];
                            let mut left = n;
                            let mut r = Ok(());
                            while left > 0 && r.is_ok() {
                                let k = left.min(z.len() as u64) as usize;
                                r = write(&mut w, &z[..k]);
                                left -= k as u64;
                            }
                            r
                        }
                        Msg::Centre { center_hz, unix } => close(&mut w).and_then(|()| {
                            w = Some(open(&cfg, center_hz, unix, &sh)?);
                            Ok(())
                        }),
                    };
                    if let Err(e) = r {
                        fail(e);
                        let _ = close(&mut w);
                    }
                }
                if let Err(e) = close(&mut w) {
                    fail(e);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok((
            Recorder {
                tx: Some(tx),
                shared: Arc::clone(&shared),
                join: Some(join),
                rate,
                center: std::cell::Cell::new(center),
            },
            RecorderView(shared),
        ))
    }

    fn send(&self, m: Msg) {
        if let Some(tx) = &self.tx {
            match tx.try_send(m) {
                Ok(()) => {}
                Err(TrySendError::Full(Msg::Frames(f))) => {
                    self.shared
                        .dropped
                        .fetch_add(f.len() as u64, Ordering::Relaxed);
                }
                // zeros and centre changes are rare; if the queue is full the writer is far behind: count nothing, the next frames
                // will be counted
                Err(_) => {}
            }
        }
    }

    /// Frames of the stream, in order.
    pub fn frames(&self, f: &[Frame]) {
        self.send(Msg::Frames(f.to_vec()));
    }

    /// `lost` frames of the stream are gone: written as zeros when the loss is known and not longer than a few seconds.
    pub fn gap(&self, lost: Option<u64>) {
        if let Some(n) = lost {
            if n <= MAX_PAD_S * u64::from(self.rate) {
                self.send(Msg::Zeros(n));
            }
        }
    }

    /// The centre moved: the next frames go to a new file (a retune to the centre in force changes nothing).
    pub fn retune(&self, center_hz: f64, unix: Option<f64>) {
        // the same centre again (a device that reports its start as a retune) keeps the file
        if (center_hz - self.center.get()).abs() < 0.5 {
            return;
        }
        self.center.set(center_hz);
        self.send(Msg::Centre { center_hz, unix });
    }

    /// Whether the recording stopped by itself (a write error); the text is in [`RecorderState::error`].
    pub fn failed(&self) -> bool {
        self.shared.failed.load(Ordering::Relaxed)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        // closing the queue ends the thread after it has written what is in it
        self.tx = None;
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use cw_iq::iqfile::IqReader;

    fn dir(name: &str) -> PathBuf {
        let d = cw_testkit::temp_dir().join(format!("cw-sdr-rec-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn cfg(dir: &std::path::Path) -> RecorderConfig {
        RecorderConfig {
            dir: dir.to_path_buf(),
            sample_rate: 48_000,
            center_hz: 7_010_000.0,
            start_unix: Some(1_700_000_000.0),
            name: Box::new(|u, c| format!("t{}_{}_iq.wav", u as u64, c as u64)),
            xattr: BTreeMap::new(),
        }
    }

    fn frames(n: usize, v: f32) -> Vec<Frame> {
        vec![(v, -v); n]
    }

    #[test]
    fn frames_gaps_and_a_retune_make_files_of_the_right_length() {
        let d = dir("a");
        let (r, view) = Recorder::start(cfg(&d)).unwrap();
        r.frames(&frames(1000, 0.25));
        r.gap(Some(500));
        r.frames(&frames(100, 0.5));
        r.retune(7_020_000.0, Some(1_700_000_100.0));
        r.frames(&frames(200, 0.75));
        drop(r);
        let s = view.state();
        assert_eq!(s.files, 2);
        assert_eq!(s.frames, 1000 + 500 + 100 + 200);
        assert!(s.error.is_empty(), "{}", s.error);
        let a = IqReader::open(&d.join("t1700000000_7010000_iq.wav")).unwrap();
        assert_eq!(a.meta().center_hz, Some(7_010_000.0));
        assert_eq!(a.meta().frames, 1600);
        let b = IqReader::open(&d.join("t1700000100_7020000_iq.wav")).unwrap();
        assert_eq!(b.meta().center_hz, Some(7_020_000.0));
        assert_eq!(b.meta().frames, 200);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_unwritable_directory_is_an_error_text_not_a_panic() {
        // a directory under a plain file cannot be created, on any system
        let file = dir("file");
        std::fs::write(&file, b"x").unwrap();
        let c = cfg(&file.join("x"));
        assert!(Recorder::start(c).is_err());
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn an_unknown_or_huge_loss_is_not_padded() {
        let d = dir("b");
        let (r, view) = Recorder::start(cfg(&d)).unwrap();
        r.frames(&frames(10, 0.1));
        r.gap(None);
        r.gap(Some(1 << 40));
        drop(r);
        assert_eq!(view.state().frames, 10);
        let _ = std::fs::remove_dir_all(&d);
    }
}
