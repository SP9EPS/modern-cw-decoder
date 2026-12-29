//! Work on a thread beside the window (T44.38, T44.42): the thread leaves its answer, the window takes it when it is there. Dropping a [`Job`]
//! gives the work up: the window does not wait for it, and whatever comes of it is dropped in its thread.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

/// How often [`Job::wait`] looks.
const LOOK: Duration = Duration::from_millis(5);

struct Slot<T> {
    answer: Option<Result<T, String>>,
    /// The window took the answer, or does not want it any more.
    over: bool,
}

/// Where the thread leaves its answer.
pub struct Place<T> {
    slot: Mutex<Slot<T>>,
    changed: Condvar,
}

impl<T> Place<T> {
    fn lock(&self) -> MutexGuard<'_, Slot<T>> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether nobody waits for the answer any more.
    pub fn over(&self) -> bool {
        self.lock().over
    }

    /// Leaves the answer for the window and waits until it is taken or given up; what is left is closed here, not in the window.
    pub fn leave(&self, answer: T) {
        let mut slot = self.lock();
        slot.answer = Some(Ok(answer));
        self.changed.notify_all();
        while !slot.over {
            slot = self
                .changed
                .wait(slot)
                .unwrap_or_else(PoisonError::into_inner);
        }
        let left = slot.answer.take();
        drop(slot);
        drop(left);
    }
}

/// Work that is under way.
pub struct Job<T> {
    place: Arc<Place<T>>,
    thread: Option<JoinHandle<()>>,
}

impl<T: Send + 'static> Job<T> {
    /// Starts `work` on a thread called `name`; it leaves its answer in the place it is given.
    pub fn start(name: &str, work: impl FnOnce(&Place<T>) + Send + 'static) -> Job<T> {
        let place = Arc::new(Place {
            slot: Mutex::new(Slot {
                answer: None,
                over: false,
            }),
            changed: Condvar::new(),
        });
        let there = place.clone();
        let thread = std::thread::Builder::new()
            .name(name.to_string())
            .spawn(move || work(&there));
        let thread = match thread {
            Ok(t) => Some(t),
            Err(e) => {
                place.lock().answer = Some(Err(e.to_string()));
                None
            }
        };
        Job { place, thread }
    }
}

impl<T> Job<T> {
    /// The answer, when it is there; `Err` when the thread did not start or ended without one.
    pub fn take(&self) -> Option<Result<T, String>> {
        // looked at before the slot: a thread that has ended leaves nothing more
        let ended = self.thread.as_ref().is_none_or(JoinHandle::is_finished);
        let mut slot = self.place.lock();
        let answer = slot
            .answer
            .take()
            .or_else(|| (ended && !slot.over).then(|| Err("the start failed".to_string())));
        if answer.is_some() {
            slot.over = true;
            self.place.changed.notify_all();
        }
        answer
    }

    /// Waits for the answer (before the window is there, and the tests).
    pub fn wait(&self) -> Result<T, String> {
        loop {
            if let Some(a) = self.take() {
                return a;
            }
            std::thread::sleep(LOOK);
        }
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.place.lock().over = true;
        self.place.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Instant;

    #[test]
    fn the_answer_is_there_when_the_thread_has_left_it() {
        let (go, wait) = channel::<()>();
        let job = Job::start("t", move |place| {
            wait.recv().ok();
            place.leave(7);
        });
        assert!(job.take().is_none());
        go.send(()).unwrap();
        assert_eq!(job.wait(), Ok(7));
        assert!(job.take().is_none(), "it is taken once");
    }

    #[test]
    fn a_thread_that_dies_is_an_answer_too() {
        let job: Job<()> = Job::start("t", |_| {});
        assert!(job.wait().is_err());
    }

    #[test]
    fn work_that_was_given_up_is_dropped_in_its_thread_and_nobody_waits_for_it() {
        struct Tell(std::sync::mpsc::Sender<std::thread::ThreadId>);
        impl Drop for Tell {
            fn drop(&mut self) {
                self.0.send(std::thread::current().id()).ok();
            }
        }
        let (go, wait) = channel::<()>();
        let (told, tell) = channel();
        let job = Job::start("t", move |place| {
            wait.recv().ok();
            assert!(place.over());
            place.leave(Tell(told));
        });
        let t0 = Instant::now();
        drop(job);
        assert!(t0.elapsed() < Duration::from_millis(500));
        go.send(()).unwrap();
        let by = tell.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_ne!(by, std::thread::current().id());
    }
}
