//! The "Open WAV..." file dialog: the system dialog of the `rfd` crate
//! runs on a thread of its own, so the window keeps drawing while it is open, and the chosen path comes
//! back through a channel that the window polls once per frame.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// What the dialog runs: it blocks until the person chooses or cancels, and returns the path.
type Dialog = Box<dyn FnOnce() -> Option<PathBuf> + Send>;

/// A dialog that returns nothing sooner than this did not open at all (no portal and no `zenity` on Linux):
/// nobody cancels a dialog in a tenth of a second. `rfd` 0.18 gives no error from `pick_file` (only `None`), so
/// there is no message of the system to show. A portal that fails slowly (a D-Bus timeout of seconds) looks like a
/// cancel and nothing is said: the field for the path stays usable and dropping a file works.
pub const NOT_OPENED_WITHIN: Duration = Duration::from_millis(150);

/// How a dialog ended.
#[derive(Debug, PartialEq)]
enum Answer {
    /// A file was chosen.
    Picked(PathBuf),
    /// The person cancelled.
    Cancelled,
    /// The dialog returned at once without a choice: it is not available on this system.
    NotOpened,
}

/// The file dialog of the WAV button: at most one dialog is open at a time.
#[derive(Default)]
pub struct WavPicker {
    pending: Option<Receiver<Answer>>,
    /// The last dialog did not open (read once by [`WavPicker::take_not_opened`]).
    not_opened: bool,
}

#[cfg(test)]
thread_local! {
    /// What the system dialog answers in the test of this thread: a path, or a cancel (`Some(None)`).
    pub static TEST_ANSWER: std::cell::RefCell<Option<Option<PathBuf>>> = const { std::cell::RefCell::new(None) };
}

/// The system dialog, started in the folder of `current` when there is one. `parent` is a dialog that already
/// has the main window as its parent (built on the window's thread; the window handle cannot be had on the
/// thread of the dialog): the dialog is then modal to the window and cannot open behind it.
fn system_dialog(current: PathBuf, parent: Option<rfd::FileDialog>) -> Dialog {
    Box::new(move || {
        let mut dialog = base_dialog(parent);
        if let Some(dir) = start_dir(&current) {
            dialog = dialog.set_directory(dir);
        }
        dialog.pick_file()
    })
}

/// The dialog to build on: the one that has the window as its parent when there is one, otherwise a fresh one
/// (`fresh` is not called then). The parent must be the very dialog that is used: a new one would open behind the window.
fn choose_base<D>(parent: Option<D>, fresh: impl FnOnce() -> D) -> D {
    parent.unwrap_or_else(fresh)
}

/// The dialog to start from, with the WAV filter.
fn base_dialog(parent: Option<rfd::FileDialog>) -> rfd::FileDialog {
    choose_base(parent, rfd::FileDialog::new).add_filter("WAV", &["wav", "wave"])
}

/// The folder the dialog opens in: the folder of the current file when it exists.
fn start_dir(current: &std::path::Path) -> Option<&std::path::Path> {
    current.parent().filter(|d| d.is_dir())
}

impl WavPicker {
    /// True while a dialog is open (the button waits for it).
    pub fn is_open(&self) -> bool {
        self.pending.is_some()
    }

    /// Opens the system dialog (in the folder of `current`); `wake` is called when it closes, to draw the
    /// window again. Does nothing while a dialog is open.
    pub fn open(
        &mut self,
        current: PathBuf,
        parent: Option<rfd::FileDialog>,
        wake: impl FnOnce() + Send + 'static,
    ) {
        self.open_with(system_dialog(current, parent), wake);
    }

    /// Like [`WavPicker::open`] with the dialog given (tests give one that answers at once).
    pub fn open_with(&mut self, dialog: Dialog, wake: impl FnOnce() + Send + 'static) {
        if self.pending.is_some() {
            return;
        }
        // no window of the system opens over the person who runs the random operator
        #[cfg(test)]
        let dialog = match TEST_ANSWER.with(|a| a.borrow().clone()) {
            Some(answer) => Box::new(move || {
                std::thread::sleep(NOT_OPENED_WITHIN);
                answer
            }),
            None => dialog,
        };
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new()
            .name("wav-dialog".into())
            .spawn(move || {
                let started = Instant::now();
                let answer = match dialog() {
                    Some(path) => Answer::Picked(path),
                    None if started.elapsed() < NOT_OPENED_WITHIN => Answer::NotOpened,
                    None => Answer::Cancelled,
                };
                // the window may be gone by the time the person answers: a failed send is fine
                let _ = tx.send(answer);
                wake();
            });
        if spawned.is_ok() {
            self.pending = Some(rx);
        }
    }

    /// True once after a dialog that did not open at all (the window says so and points to dropping a file).
    pub fn take_not_opened(&mut self) -> bool {
        std::mem::take(&mut self.not_opened)
    }

    /// The path chosen since the last call, once: `None` while the dialog is open, after a cancel and
    /// when no dialog was opened.
    pub fn poll(&mut self) -> Option<PathBuf> {
        let rx = self.pending.as_ref()?;
        match rx.try_recv() {
            Ok(answer) => {
                self.pending = None;
                match answer {
                    Answer::Picked(path) => Some(path),
                    Answer::Cancelled => None,
                    Answer::NotOpened => {
                        self.not_opened = true;
                        None
                    }
                }
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.pending = None;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn wait_for(p: &mut WavPicker) -> Option<PathBuf> {
        let t0 = Instant::now();
        while p.is_open() && t0.elapsed() < Duration::from_secs(5) {
            if let Some(path) = p.poll() {
                return Some(path);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    #[test]
    fn the_chosen_path_comes_back_once_and_the_window_is_woken() {
        let mut p = WavPicker::default();
        assert!(!p.is_open() && p.poll().is_none());
        let woken = Arc::new(AtomicBool::new(false));
        let w = woken.clone();
        p.open_with(Box::new(|| Some(PathBuf::from("a.wav"))), move || {
            w.store(true, Ordering::SeqCst)
        });
        assert_eq!(wait_for(&mut p), Some(PathBuf::from("a.wav")));
        assert!(!p.is_open() && p.poll().is_none());
        assert!(woken.load(Ordering::SeqCst));
    }

    #[test]
    fn a_cancel_gives_nothing_and_frees_the_button() {
        let mut p = WavPicker::default();
        p.open_with(
            Box::new(|| {
                // the person looks at the dialog for a moment, then cancels
                std::thread::sleep(NOT_OPENED_WITHIN + Duration::from_millis(60));
                None
            }),
            || {},
        );
        assert_eq!(wait_for(&mut p), None);
        assert!(!p.is_open());
        assert!(!p.take_not_opened(), "a cancel is not a missing dialog");
    }

    #[test]
    fn a_dialog_that_returns_at_once_without_a_choice_is_reported_as_not_opened() {
        let mut p = WavPicker::default();
        p.open_with(Box::new(|| None), || {});
        assert_eq!(wait_for(&mut p), None);
        assert!(!p.is_open());
        assert!(p.take_not_opened());
        assert!(!p.take_not_opened(), "reported once");
    }

    #[test]
    fn the_dialog_with_the_window_as_its_parent_is_the_one_that_is_used() {
        // the handles of the window are not at hand in a test and a dialog of `rfd` cannot be looked into, so the choice is
        // tested on stand-ins: the parent is used as it is and no other dialog is made; without one a fresh dialog is made
        let mut made = 0;
        let used = choose_base(Some("with the window as parent"), || {
            made += 1;
            "fresh"
        });
        assert_eq!((used, made), ("with the window as parent", 0));
        let used = choose_base(None, || {
            made += 1;
            "fresh"
        });
        assert_eq!((used, made), ("fresh", 1));
        // the real dialogs are built either way (they are not shown)
        drop(base_dialog(None));
        drop(base_dialog(Some(rfd::FileDialog::new())));
        drop(system_dialog(PathBuf::from("a/b.wav"), None));
    }

    #[test]
    fn the_dialog_opens_in_the_folder_of_the_current_file_when_it_exists() {
        let dir = cw_testkit::temp_dir();
        let file = dir.join("some.wav");
        assert_eq!(start_dir(&file), Some(dir.as_path()));
        assert_eq!(start_dir(&PathBuf::from("no-such-folder-xyz/a.wav")), None);
    }

    #[test]
    fn a_second_open_waits_for_the_first_dialog() {
        let mut p = WavPicker::default();
        let (release_tx, release_rx) = channel::<()>();
        p.open_with(
            Box::new(move || {
                let _ = release_rx.recv();
                Some(PathBuf::from("first.wav"))
            }),
            || {},
        );
        assert!(p.is_open());
        p.open_with(Box::new(|| Some(PathBuf::from("second.wav"))), || {});
        let _ = release_tx.send(());
        assert_eq!(wait_for(&mut p), Some(PathBuf::from("first.wav")));
    }
}
