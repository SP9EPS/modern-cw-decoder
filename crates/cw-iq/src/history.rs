//! The recent frames of a stream (T44.30), kept in blocks of [`BLOCK`] frames on absolute frame numbers. Nothing is ever moved: a
//! new block takes the memory of the oldest one that is no longer needed. The blocks are shared (`Arc`), so the decoding of a
//! track can read them on another thread while the band itself is not touched.

use crate::live::Frame;
use std::collections::VecDeque;
use std::sync::Arc;

/// Frames of a block. A reader asks for pieces that do not cross a multiple of this number.
pub(crate) const BLOCK: u64 = 16_384;

/// The frames `start() .. end` of a stream that may still be read.
///
/// `start` follows a fixed rule (see [`History::push`]) that the choice of the first frame of a track depends on. The memory
/// follows what can really be asked for: the caller of `push` names the oldest frame anybody may still read, and blocks
/// before it are given up even when the rule would keep them.
pub(crate) struct History {
    blocks: VecDeque<Arc<Vec<Frame>>>,
    /// Number of the first frame of the first block (a multiple of [`BLOCK`]).
    first: u64,
    start: u64,
    end: u64,
}

/// Blocks of a [`History`] from some frame on; cheap to make and independent of it.
#[derive(Clone, Default)]
pub(crate) struct Frames {
    blocks: Vec<Arc<Vec<Frame>>>,
    first: u64,
    start: u64,
}

fn piece(blocks: Option<&Arc<Vec<Frame>>>, from: u64, to: u64) -> Option<&[Frame]> {
    let base = from / BLOCK * BLOCK;
    blocks?.get((from - base) as usize..(to.checked_sub(base)?) as usize)
}

impl History {
    /// An empty history of a stream whose next frame has the number `at`.
    pub(crate) fn new(at: u64) -> History {
        History {
            blocks: VecDeque::new(),
            first: at / BLOCK * BLOCK,
            start: at,
            end: at,
        }
    }

    /// The oldest frame a track may start from.
    pub(crate) fn start(&self) -> u64 {
        self.start
    }

    /// The number of the next frame.
    pub(crate) fn end(&self) -> u64 {
        self.end
    }

    /// Appends frames. When more than one and a half of `cap` frames are then on record, the record starts anew `cap` frames
    /// before the end (the rule of [`History::start`]). `needed`: no frame before this one will be read from now on.
    pub(crate) fn push(&mut self, frames: &[Frame], cap: u64, needed: u64) {
        let mut rest = frames;
        while !rest.is_empty() {
            let at = self.end % BLOCK;
            if at == 0 || self.blocks.is_empty() {
                let b = self.fresh(at as usize, needed);
                self.blocks.push_back(Arc::new(b));
            }
            let Some(last) = self.blocks.back_mut() else {
                break;
            };
            let (now, later) = rest.split_at(rest.len().min((BLOCK - at) as usize));
            // nobody holds the last block between two steps, so this does not copy it
            Arc::make_mut(last).extend_from_slice(now);
            self.end += now.len() as u64;
            rest = later;
        }
        if self.end - self.start > cap + cap / 2 {
            self.start = self.end - cap;
        }
    }

    /// An empty block (after `at` frames of filling: the stream may start inside a block). At most two old blocks go for one
    /// new, one of them to be used again: after the rule has moved `start` by a long way the memory is given back little by
    /// little, not in one long pause.
    fn fresh(&mut self, at: usize, needed: u64) -> Vec<Frame> {
        if self.blocks.is_empty() {
            self.first = self.end / BLOCK * BLOCK;
        }
        let floor = self.start.max(needed);
        let mut spare: Option<Vec<Frame>> = None;
        for _ in 0..2 {
            if self.blocks.is_empty() || self.first + BLOCK > floor {
                break;
            }
            let old = self.blocks.pop_front();
            self.first += BLOCK;
            spare = spare.or(old.and_then(|b| Arc::try_unwrap(b).ok()));
        }
        let mut v = spare.unwrap_or_else(|| Vec::with_capacity(BLOCK as usize));
        v.clear();
        v.resize(at, (0.0, 0.0));
        v
    }

    /// The blocks from frame `from` on, to be read while the history is not at hand.
    pub(crate) fn since(&self, from: u64) -> Frames {
        let skip = ((from.max(self.first) - self.first) / BLOCK) as usize;
        Frames {
            blocks: self.blocks.iter().skip(skip).cloned().collect(),
            first: self.first + skip as u64 * BLOCK,
            start: self.start,
        }
    }

    /// The frames `from .. to` (within one block); `None` when they are not here.
    pub(crate) fn get(&self, from: u64, to: u64) -> Option<&[Frame]> {
        let i = from.checked_sub(self.first)? / BLOCK;
        piece(self.blocks.get(i as usize), from, to)
    }

    /// Memory in use, frames.
    #[cfg(test)]
    pub(crate) fn held(&self) -> u64 {
        self.blocks.len() as u64 * BLOCK
    }
}

impl Frames {
    /// The oldest frame a track may be read from (as [`History::start`] when this was made).
    pub(crate) fn start(&self) -> u64 {
        self.start
    }

    /// The frames `from .. to` (within one block); `None` when they are not here.
    pub(crate) fn get(&self, from: u64, to: u64) -> Option<&[Frame]> {
        let i = from.checked_sub(self.first)? / BLOCK;
        piece(self.blocks.get(i as usize), from, to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::rng::Rng;

    fn frames(from: u64, n: usize) -> Vec<Frame> {
        (0..n as u64)
            .map(|k| ((from + k) as f32, -((from + k) as f32)))
            .collect()
    }

    /// The history gives the frames of a plain vector with the same rule (the form before T44.30), whatever the pieces.
    #[test]
    fn it_equals_a_vector_that_drops_its_start() {
        let cap = 5 * BLOCK + 77;
        for at in [0u64, 1, BLOCK - 1, BLOCK, 3 * BLOCK + 500] {
            let mut rng = Rng::from_seed(at + 1);
            let mut h = History::new(at);
            let (mut v, mut v_start, mut end) = (Vec::<Frame>::new(), at, at);
            for _ in 0..400 {
                let n = match rng.int_range(0, 4) {
                    0 => 1,
                    1 => BLOCK as usize,
                    2 => rng.int_range(1, 200) as usize,
                    _ => rng.int_range(1, 3 * BLOCK as i64) as usize,
                };
                let x = frames(end, n);
                h.push(&x, cap, 0);
                v.extend_from_slice(&x);
                end += n as u64;
                if v.len() as u64 > cap + cap / 2 {
                    let drop = v.len() - cap as usize;
                    v.drain(..drop);
                    v_start += drop as u64;
                }
                assert_eq!(h.start(), v_start);
                // any piece inside a block, from the history and from the blocks taken out of it
                let from = v_start + rng.int_range(0, (end - v_start) as i64) as u64;
                let to = end.min((from / BLOCK + 1) * BLOCK);
                let want = &v[(from - v_start) as usize..(to - v_start) as usize];
                assert_eq!(h.get(from, to).unwrap(), want);
                let out = h.since(from);
                assert_eq!(out.start(), v_start);
                assert_eq!(out.get(from, to).unwrap(), want);
            }
        }
    }

    #[test]
    fn frames_nobody_needs_are_given_up_and_the_others_stay() {
        let cap = 40 * BLOCK;
        let mut h = History::new(0);
        let mut end = 0u64;
        for _ in 0..200 {
            let needed = end.saturating_sub(3 * BLOCK);
            h.push(&frames(end, BLOCK as usize), cap, needed);
            end += BLOCK;
            // what is needed can be read, also when it lies before the last block
            let from = needed.max(h.start());
            assert_eq!(h.get(from, from + 5).unwrap(), &frames(from, 5)[..]);
        }
        assert!(h.held() <= 5 * BLOCK, "{} frames held", h.held());
        // the rule does not look at what is needed
        assert!(end - h.start() >= cap);
        // frames that are gone are not there (and do not panic)
        assert!(h.get(h.start(), h.start() + 1).is_none());
        assert!(h.get(end - 1, end + 1).is_none());
        // a reader that needs more later finds what was kept; the memory grows again only with new frames
        for _ in 0..20 {
            h.push(&frames(end, BLOCK as usize), cap, end - 3 * BLOCK);
            end += BLOCK;
        }
        assert!(h.held() <= 5 * BLOCK);
    }

    #[test]
    fn blocks_in_use_elsewhere_keep_their_frames() {
        let mut h = History::new(0);
        h.push(&frames(0, 2 * BLOCK as usize), 2 * BLOCK, 0);
        let out = h.since(0);
        for k in 2..12u64 {
            h.push(&frames(k * BLOCK, BLOCK as usize), 2 * BLOCK, k * BLOCK);
        }
        assert_eq!(out.get(3, 9).unwrap(), &frames(3, 6)[..]);
        assert_eq!(
            out.get(BLOCK + 3, BLOCK + 9).unwrap(),
            &frames(BLOCK + 3, 6)[..]
        );
    }

    /// Memory freed little by little: after the rule has moved the start by half the capacity, a push gives up at most two blocks.
    #[test]
    fn the_memory_is_given_back_gradually() {
        let cap = 20 * BLOCK;
        let mut h = History::new(0);
        let mut end = 0u64;
        let mut before = 0u64;
        for _ in 0..100 {
            h.push(&frames(end, BLOCK as usize), cap, 0);
            end += BLOCK;
            assert!(h.held() + BLOCK >= before, "{} after {before}", h.held());
            assert!(h.held() <= cap + cap / 2 + 2 * BLOCK);
            before = h.held();
        }
    }
}
