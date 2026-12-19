//! Progress and cancellation of the long passes over an IQ file (T43.1b): the callback is called after every block of
//! a pass, on the thread that called the function; it returns [`Flow::Cancel`] to stop the pass.

/// What a pass is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The index pass (T43.3b): statistics and the waterfall pyramid in one read of the whole file.
    Index,
    /// The statistics pass of the scan (zero runs, gaps, level), the whole file.
    Stats,
    /// The spectrum pass of the scan (detection of tracks), the whole file.
    Spectrum,
    /// The decoding of the tracks, block by block (frames from the first track window to the last).
    Decode,
    /// The decoding with the channel memory (SPEC §12.9): the unit is a chain of tracks, not a frame.
    Chains,
}

/// A report of a pass: `done` of `total` units (frames, or chains for [`Phase::Chains`]); `done <= total`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    /// The pass.
    pub phase: Phase,
    /// Units done.
    pub done: u64,
    /// Units in the pass.
    pub total: u64,
}

/// The answer of a progress callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    /// Go on.
    Continue,
    /// Stop: the function returns [`crate::IqError::Cancelled`] (no partial result).
    Cancel,
}

/// A callback that never cancels.
pub fn no_progress(_: Progress) -> Flow {
    Flow::Continue
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_progress_continues() {
        let p = Progress {
            phase: Phase::Decode,
            done: 1,
            total: 2,
        };
        assert_eq!(no_progress(p), Flow::Continue);
    }
}
