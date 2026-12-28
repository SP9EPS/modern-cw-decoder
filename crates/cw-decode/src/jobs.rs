//! Work done after the end of a transmission (T8.5, T69.2): a bounded number of searches on their own threads, so that they do not
//! stall the audio processing, or on the calling thread where there are no threads (wasm). A job of the calling thread may wait for something
//! that is made elsewhere ([`Step::Waits`], T67.27); the jobs after it begin when it is over, so the results are those of jobs that never wait.
//!
//! One mechanism for everything that reads a finished transmission again: the revisions of the CW decoder
//! ([`crate::context::ContextBuf`]) and of the RTTY receiver.

use std::collections::VecDeque;
use std::thread::JoinHandle;

/// Jobs running at once, unless [`AfterJobs::set_most_threads`] says otherwise; one more and [`AfterJobs::submit`] waits for the oldest.
pub const MAX_PENDING: usize = 4;

/// How a job that waits is asked for its result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Whether it is there.
    Look,
    /// It is needed now: what is not there is made here.
    Now,
    /// There is no time for it any more: the job ends without what it waits for.
    Without,
}

/// What a job that waits is asked with: it gives the result when that is there, and in any case when the [`Call`] is not [`Call::Look`].
pub type Wait<T> = Box<dyn FnMut(Call) -> Option<T> + Send>;

/// What a job has come to.
pub enum Step<T> {
    /// Its result.
    Done(T),
    /// It waits for something that is made elsewhere.
    Waits(Wait<T>),
}

impl<T: 'static> Step<T> {
    /// The step to `f` of the result.
    pub fn map<U>(self, f: impl FnOnce(T) -> U + Send + 'static) -> Step<U> {
        match self {
            Step::Done(t) => Step::Done(f(t)),
            Step::Waits(mut wait) => {
                let mut f = Some(f);
                Step::Waits(Box::new(move |call| {
                    let t = wait(call)?;
                    f.take().map(|f| f(t))
                }))
            }
        }
    }

    /// The result, when it is there or `call` asks for it in any case; else what goes on waiting.
    fn ask(self, call: Call) -> Result<T, Wait<T>> {
        match self {
            Step::Done(t) => Ok(t),
            Step::Waits(mut wait) => match wait(call) {
                Some(t) => Ok(t),
                None => Err(wait),
            },
        }
    }
}

/// A job of the calling thread, until it is over.
enum Inline<T> {
    New(Box<dyn FnOnce() -> Step<T> + Send>),
    Begun(Wait<T>),
}

/// The jobs that are running, each with the tag its caller knows it by.
pub struct AfterJobs<G, T> {
    inline: bool,
    pending: Vec<(G, JoinHandle<Option<T>>)>,
    /// Jobs of the calling thread: the first one has begun and waits, the others follow it.
    queue: VecDeque<(G, Inline<T>)>,
    /// The most jobs in `queue`.
    most_here: usize,
    /// The most jobs in `pending`.
    most_threads: usize,
}

impl<G, T: Send + 'static> Default for AfterJobs<G, T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<G, T: Send + 'static> AfterJobs<G, T> {
    /// No jobs; on threads, except on a target without them.
    pub fn new() -> Self {
        AfterJobs {
            inline: cfg!(target_family = "wasm"),
            pending: Vec::new(),
            queue: VecDeque::new(),
            most_here: MAX_PENDING,
            most_threads: MAX_PENDING,
        }
    }

    /// Runs every later job on the calling thread (`true`) or on a thread of its own (`false`).
    pub fn set_inline(&mut self, inline: bool) {
        self.inline = inline;
    }

    /// Lets so many jobs of the calling thread wait, in place of [`MAX_PENDING`].
    pub fn set_most_here(&mut self, most: usize) {
        self.most_here = most.max(1);
    }

    /// Lets so many jobs run on threads at once, in place of [`MAX_PENDING`].
    pub fn set_most_threads(&mut self, most: usize) {
        self.most_threads = most.max(1);
    }

    /// Whether the jobs run on the calling thread.
    pub fn is_inline(&self) -> bool {
        self.inline
    }

    /// Number of jobs not collected yet.
    pub fn len(&self) -> usize {
        self.pending.len() + self.queue.len()
    }

    /// True when every job has been collected.
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty() && self.queue.is_empty()
    }

    /// Starts `job`. Returns the results that came out on the way, oldest first: of the jobs waited for because
    /// [`MAX_PENDING`] were running, or of this one when it ran on the calling thread. `None` in place of a result: the job panicked.
    pub fn submit(
        &mut self,
        tag: G,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Vec<(G, Option<T>)> {
        self.submit_steps(tag, || Step::Done(job()))
    }

    /// [`AfterJobs::submit`] for a job that may wait for something. On a thread it makes that itself; on the calling thread it is asked again by
    /// [`AfterJobs::take_finished`], and when [`MAX_PENDING`] jobs are there (or [`AfterJobs::set_most_here`]) the oldest one ends without it.
    pub fn submit_steps(
        &mut self,
        tag: G,
        job: impl FnOnce() -> Step<T> + Send + 'static,
    ) -> Vec<(G, Option<T>)> {
        let mut out = Vec::new();
        if self.inline {
            while self.queue.len() >= self.most_here {
                out.extend(self.first(Call::Without));
            }
            self.queue.push_back((tag, Inline::New(Box::new(job))));
            out.extend(self.take_finished());
            return out;
        }
        while self.pending.len() >= self.most_threads {
            out.extend(self.join_oldest());
        }
        let job = || job().ask(Call::Now).ok();
        self.pending.push((tag, std::thread::spawn(job)));
        out
    }

    /// The result of the first job of the calling thread, which begins if it has not; `None` when it goes on waiting, and without one.
    fn first(&mut self, call: Call) -> Option<(G, Option<T>)> {
        let (tag, job) = self.queue.pop_front()?;
        let step = match job {
            Inline::New(job) => job(),
            Inline::Begun(wait) => Step::Waits(wait),
        };
        match step.ask(call) {
            Ok(t) => Some((tag, Some(t))),
            Err(wait) if call == Call::Look => {
                self.queue.push_front((tag, Inline::Begun(wait)));
                None
            }
            Err(_) => Some((tag, None)),
        }
    }

    /// The tag of the job of the calling thread that comes to its end next, if one waits there.
    pub fn next_here(&self) -> Option<&G> {
        self.queue.front().map(|x| &x.0)
    }

    /// Ends the first job of the calling thread now, without what it waits for ([`Call::Without`]); `None` when there is none.
    pub fn give_up_first(&mut self) -> Option<(G, Option<T>)> {
        self.first(Call::Without)
    }

    /// Waits for the oldest job; `None` when there is none.
    pub fn join_oldest(&mut self) -> Option<(G, Option<T>)> {
        if self.pending.is_empty() {
            return self.first(Call::Now);
        }
        let (tag, h) = self.pending.remove(0);
        Some((tag, h.join().ok().flatten()))
    }

    /// The results of the jobs that have finished, without waiting, in the order the jobs were started.
    pub fn take_finished(&mut self) -> Vec<(G, Option<T>)> {
        let mut out = Vec::new();
        while let Some(done) = self.first(Call::Look) {
            out.push(done);
        }
        let mut i = 0;
        while i < self.pending.len() {
            if self.pending[i].1.is_finished() {
                let (tag, h) = self.pending.remove(i);
                out.push((tag, h.join().ok().flatten()));
            } else {
                i += 1;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn jobs_come_back_with_their_tags_in_order_and_no_more_than_the_limit_run() {
        let mut jobs: AfterJobs<usize, usize> = AfterJobs::new();
        let mut got = Vec::new();
        for i in 0..3 * MAX_PENDING {
            got.extend(jobs.submit(i, move || i * i));
            assert!(jobs.len() <= MAX_PENDING);
        }
        while let Some(r) = jobs.join_oldest() {
            got.push(r);
        }
        assert!(jobs.is_empty());
        let want: Vec<_> = (0..3 * MAX_PENDING).map(|i| (i, Some(i * i))).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn an_inline_job_runs_on_the_calling_thread() {
        let mut jobs: AfterJobs<(), std::thread::ThreadId> = AfterJobs::default();
        assert_eq!(jobs.is_inline(), cfg!(target_family = "wasm"));
        jobs.set_inline(true);
        assert!(jobs.is_inline());
        let got = jobs.submit((), || std::thread::current().id());
        assert_eq!(got, vec![((), Some(std::thread::current().id()))]);
        assert!(jobs.is_empty() && jobs.take_finished().is_empty());
    }

    #[test]
    fn a_job_that_panics_gives_no_result_and_the_others_go_on() {
        let mut jobs: AfterJobs<u8, u8> = AfterJobs::new();
        jobs.submit(1, || panic!("a job that fails, on purpose"));
        jobs.submit(2, || 7);
        let mut got = Vec::new();
        while got.len() < 2 {
            got.extend(jobs.take_finished());
            std::thread::yield_now();
        }
        got.sort_unstable();
        assert_eq!(got, vec![(1, None), (2, Some(7))]);
    }

    /// A job that waits until `there` holds its number, and tells how it ended.
    fn waiting(i: u32, there: &Arc<Mutex<Vec<u32>>>) -> impl FnOnce() -> Step<(u32, Call)> + Send {
        let there = Arc::clone(there);
        move || {
            Step::Waits(Box::new(move |call| {
                let is_there = there.lock().unwrap().contains(&i);
                (is_there || call != Call::Look)
                    .then_some((i, if is_there { Call::Look } else { call }))
            }))
        }
    }

    #[test]
    fn a_job_that_waits_holds_up_the_ones_after_it_and_nothing_else() {
        let there = Arc::new(Mutex::new(Vec::new()));
        let begun = Arc::new(Mutex::new(0));
        let mut jobs: AfterJobs<u32, (u32, Call)> = AfterJobs::new();
        jobs.set_inline(true);
        assert!(jobs.submit_steps(0, waiting(0, &there)).is_empty());
        let at = Arc::clone(&begun);
        let quick = move || {
            *at.lock().unwrap() += 1;
            (1, Call::Look)
        };
        assert!(jobs.submit(1, quick).is_empty() && jobs.take_finished().is_empty());
        assert!(jobs.submit_steps(2, waiting(2, &there)).is_empty());
        assert_eq!(
            (jobs.len(), *begun.lock().unwrap()),
            (3, 0),
            "none has begun"
        );
        there.lock().unwrap().push(2);
        assert!(jobs.take_finished().is_empty(), "the first one still waits");
        assert_eq!(jobs.next_here(), Some(&0));
        there.lock().unwrap().push(0);
        let all = [0, 1, 2].map(|i| (i, Some((i, Call::Look))));
        assert_eq!(jobs.take_finished(), all);
        assert!(jobs.is_empty() && jobs.join_oldest().is_none());
    }

    #[test]
    fn a_job_on_a_thread_holds_nobody_up_below_the_limit() {
        for (most, want) in [(MAX_PENDING, 1), (16, 0)] {
            let mut jobs: AfterJobs<usize, usize> = AfterJobs::new();
            jobs.set_inline(false);
            jobs.set_most_threads(most);
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let wait = Arc::new(Mutex::new(wait));
            if want == 1 {
                // the oldest is waited for, so it has to end
                go.send(()).unwrap();
            }
            let mut done = Vec::new();
            for i in 0..=MAX_PENDING {
                let wait = Arc::clone(&wait);
                done.extend(jobs.submit(i, move || {
                    if i == 0 || want == 0 {
                        wait.lock().unwrap().recv().ok();
                    }
                    i
                }));
            }
            assert!(done.len() >= want && (want > 0 || done.is_empty()));
            drop(go);
            while let Some(x) = jobs.join_oldest() {
                done.push(x);
            }
            assert_eq!(done.len(), MAX_PENDING + 1);
        }
    }

    #[test]
    fn a_job_that_waits_ends_when_it_is_needed_and_when_there_are_too_many() {
        let there = Arc::new(Mutex::new(Vec::new()));
        let mut jobs: AfterJobs<u32, (u32, Call)> = AfterJobs::new();
        jobs.set_inline(true);
        for i in 0..MAX_PENDING as u32 {
            assert!(jobs.submit_steps(i, waiting(i, &there)).is_empty());
        }
        let done = jobs.submit_steps(9, waiting(9, &there));
        assert_eq!(done, [(0, Some((0, Call::Without)))]);
        assert_eq!(jobs.join_oldest(), Some((1, Some((1, Call::Now)))));
        assert_eq!(jobs.give_up_first(), Some((2, Some((2, Call::Without)))));
        assert_eq!(jobs.len(), MAX_PENDING - 2);
        // more of them may wait when it is said so
        let mut jobs: AfterJobs<u32, (u32, Call)> = AfterJobs::new();
        jobs.set_inline(true);
        jobs.set_most_here(MAX_PENDING + 1);
        for i in 0..=MAX_PENDING as u32 {
            assert!(jobs.submit_steps(i, waiting(i, &there)).is_empty());
        }
        let done = jobs.submit_steps(9, waiting(9, &there));
        assert_eq!(done, [(0, Some((0, Call::Without)))]);
        assert_eq!(jobs.len(), MAX_PENDING + 1);
        // on a thread a job does not wait
        let mut jobs: AfterJobs<u32, (u32, Call)> = AfterJobs::new();
        jobs.set_inline(false);
        assert!(jobs.submit_steps(5, waiting(5, &there)).is_empty());
        assert_eq!(jobs.join_oldest(), Some((5, Some((5, Call::Now)))));
    }

    #[test]
    fn the_result_of_a_step_is_changed_whenever_it_comes() {
        assert!(matches!(Step::Done(3).map(|x| x + 1), Step::Done(4)));
        let mut asked = 0;
        let wait: Wait<i32> = Box::new(move |_| {
            asked += 1;
            (asked == 3).then_some(asked)
        });
        let Step::Waits(mut wait) = Step::Waits(wait).map(|x| x * 10) else {
            panic!("it waits");
        };
        assert_eq!([0, 1, 2].map(|_| wait(Call::Look)), [None, None, Some(30)]);
    }
}
