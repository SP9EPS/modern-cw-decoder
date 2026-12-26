//! Work done after the end of a transmission (T8.5, T69.2): a bounded number of searches on their own threads, so that they do not
//! stall the audio processing, or on the calling thread where there are no threads (wasm).
//!
//! One mechanism for everything that reads a finished transmission again: the revisions of the CW decoder
//! ([`crate::context::ContextBuf`]) and of the RTTY receiver.

use std::thread::JoinHandle;

/// Jobs running at once; one more and [`AfterJobs::submit`] waits for the oldest.
pub const MAX_PENDING: usize = 4;

/// The jobs that are running, each with the tag its caller knows it by.
pub struct AfterJobs<G, T> {
    inline: bool,
    pending: Vec<(G, JoinHandle<T>)>,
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
        }
    }

    /// Runs every later job on the calling thread (`true`) or on a thread of its own (`false`).
    pub fn set_inline(&mut self, inline: bool) {
        self.inline = inline;
    }

    /// Whether the jobs run on the calling thread.
    pub fn is_inline(&self) -> bool {
        self.inline
    }

    /// Number of jobs not collected yet.
    pub fn len(&self) -> usize {
        self.pending.len()
    }

    /// True when every job has been collected.
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// Starts `job`. Returns the results that came out on the way, oldest first: of the jobs waited for because
    /// [`MAX_PENDING`] were running, or of this one when it ran on the calling thread. `None` in place of a result: the job panicked.
    pub fn submit(
        &mut self,
        tag: G,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Vec<(G, Option<T>)> {
        if self.inline {
            return vec![(tag, Some(job()))];
        }
        let mut out = Vec::new();
        while self.pending.len() >= MAX_PENDING {
            out.extend(self.join_oldest());
        }
        self.pending.push((tag, std::thread::spawn(job)));
        out
    }

    /// Waits for the oldest job; `None` when there is none.
    pub fn join_oldest(&mut self) -> Option<(G, Option<T>)> {
        if self.pending.is_empty() {
            return None;
        }
        let (tag, h) = self.pending.remove(0);
        Some((tag, h.join().ok()))
    }

    /// The results of the jobs that have finished, without waiting, in the order the jobs were started.
    pub fn take_finished(&mut self) -> Vec<(G, Option<T>)> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.pending.len() {
            if self.pending[i].1.is_finished() {
                let (tag, h) = self.pending.remove(i);
                out.push((tag, h.join().ok()));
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
}
