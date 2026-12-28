//! Whether the one card is of the station that is listened to (T67.33c): where its last letter was heard, and what the operator chose since then.

/// A station no farther than this from the chosen tone can still be the one that is heard there, Hz: the least reach, whatever the receiver follows.
const MIN_REACH_HZ: f64 = 100.0;

/// Where the station of the one card was heard, and whether the operator left it since.
#[derive(Clone, Debug, Default)]
pub(super) struct OneTone {
    /// The channel and the tone of the last letter, Hz; `None`: not known.
    heard: Option<(u32, f64)>,
    /// How far from its tone the receiver follows a station, Hz.
    follows_hz: f64,
    /// The operator chose a tone, and no letter of another channel came since. (A channel that opened before the choice can be told of after it.)
    chosen: bool,
    /// The station cannot be heard at any tone any more, and the next channel is not open yet.
    gone: bool,
    /// The station of the card is left: the card is hidden until a letter of another one comes.
    left: bool,
    /// Such a letter came since the bank was cleared.
    passed: bool,
    /// The channels with a lower id were open before one signal was picked: what they still held is no letter of it.
    picked_from: u32,
}

impl OneTone {
    /// The same after a Clear: what was tuned before it holds on.
    pub(super) fn fresh(&self) -> Self {
        OneTone {
            passed: false,
            ..self.clone()
        }
    }

    /// The operator chose the tone `hz`, from where the receiver follows a station no farther than `follows_hz`. The station is left when it is too far from
    /// there, and back when it is not.
    pub(super) fn choose(&mut self, hz: f64, follows_hz: f64) {
        (self.chosen, self.follows_hz) = (true, follows_hz);
        self.look_from(hz);
    }

    fn look_from(&mut self, hz: f64) {
        if let Some((_, at)) = self.heard {
            self.left = (at - hz).abs() > self.follows_hz.max(MIN_REACH_HZ);
        }
    }

    /// The station cannot be heard at any tone any more: the next channel is of another one, wherever it opens.
    pub(super) fn leave(&mut self) {
        self.gone = true;
    }

    /// One signal was picked from many, whose channels have ids below `next`: the card had the last exchange of any of them, and begins anew.
    pub(super) fn pick(&mut self, next: u32) {
        // what was heard last can stand at the very tone that is picked, and the caller on the card be of another one
        let left = self.left || self.heard.take().is_some();
        self.stay();
        (self.left, self.picked_from) = (left, next);
    }

    /// The card goes on with what is heard now, whatever was chosen before.
    pub(super) fn stay(&mut self) {
        (self.chosen, self.left) = (false, false);
    }

    /// The dial of the radio brought another station and the card began anew for it.
    pub(super) fn pass(&mut self) {
        self.stay();
        (self.heard, self.passed) = (None, true);
    }

    /// A channel opened at `hz`: after a choice it says better where the receiver is.
    pub(super) fn opened(&mut self, hz: f64) {
        if std::mem::take(&mut self.gone) {
            (self.heard, self.left) = (None, true);
        }
        if self.chosen || self.left {
            self.look_from(hz);
        }
    }

    /// A letter of `channel` at `hz`. `true`: it is the first one of another station, and the card begins anew.
    pub(super) fn letter(&mut self, channel: u32, hz: Option<f64>) -> bool {
        // what the channel of the station that was left still held
        let same = self.heard.is_some_and(|h| h.0 == channel) || channel < self.picked_from;
        if self.left && same {
            return false;
        }
        self.heard = hz.map(|hz| (channel, hz));
        self.chosen &= same;
        let new = std::mem::take(&mut self.left);
        self.passed |= new;
        new
    }

    /// The tone of `channel` is `hz` now.
    pub(super) fn follow(&mut self, channel: u32, hz: f64) {
        if let Some((_, at)) = self.heard.as_mut().filter(|h| h.0 == channel) {
            *at = hz;
        }
    }

    /// Every tone moved: `to` gives the new one.
    pub(super) fn moved(&mut self, to: impl Fn(f64) -> f64) {
        if let Some((_, at)) = self.heard.as_mut() {
            *at = to(*at);
        }
    }

    /// Forgets the numbers of the channels and the tone: a new session begins.
    pub(super) fn forget(&mut self) {
        (self.heard, self.picked_from) = (None, 0);
    }

    /// Whether the station of the card is left.
    pub(super) fn is_left(&self) -> bool {
        self.left
    }

    /// Whether the card began anew for another station since the Clear.
    pub(super) fn has_passed(&self) -> bool {
        self.passed
    }
}
