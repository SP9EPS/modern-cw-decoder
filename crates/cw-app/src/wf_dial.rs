//! Where the radio (or the SDR) was when each row of the waterfall was heard (FUNC8.5): the stopped picture shows the frequencies of that time and
//! tunes to the station seen then, not to what is at the same tone now. The page has the same in `web/waterfall-back.js`.

use std::collections::VecDeque;

use cw_rig::{Convention, RigState};

use crate::app::CwApp;

/// The most entries that are kept; the oldest go first.
const ENTRIES_MAX: usize = 4096;
/// The rows whose sound is kept: an entry that ends before them is not needed.
const ROWS_KEPT: u64 = cw_engine::zoom::SOUND_BLOCKS as u64;

/// What the axis of the waterfall needs of a reading: how a tone becomes a radio frequency.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AxisAt {
    pub(crate) state: RigState,
    pub(crate) conv: Convention,
}

impl AxisAt {
    /// The radio frequency at the tone `audio_hz`; `None` in a mode without such an axis.
    pub(crate) fn rf(&self, audio_hz: f64) -> Option<f64> {
        cw_rig::audio_to_rf(&self.state, audio_hz, &self.conv).ok()
    }

    /// Whether `other` is another place on the band: another mode, or 1 Hz or more away.
    fn elsewhere(&self, other: &Self) -> bool {
        self.state.mode != other.state.mode
            || (self.state.freq_hz - other.state.freq_hz).abs() >= 1.0
    }
}

/// The readings by the sound row from which they held; only changes are written.
#[derive(Debug, Default)]
pub(crate) struct DialLog {
    entries: VecDeque<(u64, Option<AxisAt>)>,
}

impl DialLog {
    /// Notes the reading at the sound row `row`. A row before the last one noted begins a new stream: what was there goes.
    pub(crate) fn note(&mut self, row: u64, at: Option<AxisAt>) {
        match self.entries.back() {
            Some(&(last, _)) if row < last => self.entries.clear(),
            Some(&(_, was)) if was == at => return,
            Some(&(last, _)) if row == last => {
                self.entries.pop_back();
            }
            _ => {}
        }
        self.entries.push_back((row, at));
        while self.entries.len() > ENTRIES_MAX
            || self
                .entries
                .get(1)
                .is_some_and(|&(r, _)| r + ROWS_KEPT <= row)
        {
            self.entries.pop_front();
        }
    }

    /// The reading at the sound row `row`: of the newest entry whose row is not later; before the first entry, the first one.
    pub(crate) fn at(&self, row: u64) -> Option<AxisAt> {
        let after = self.entries.partition_point(|&(r, _)| r <= row);
        self.entries.get(after.saturating_sub(1)).and_then(|e| e.1)
    }

    /// Forgets everything.
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }
}

impl CwApp {
    /// The reading of now, as the axis uses it; `None` without a radio or with a stale one.
    pub(crate) fn axis_now(&self) -> Option<AxisAt> {
        let r = self.rig_reading().filter(|r| !r.stale())?;
        Some(AxisAt {
            state: r.state,
            conv: self.rig_convention(),
        })
    }

    /// The reading at the newest column of the stopped picture; `None` while the live one is seen or when there was none.
    pub(crate) fn axis_then(&self) -> Option<AxisAt> {
        let row = self.state.past.as_ref()?.row();
        self.wf_view.dial_log.at(row).map(|mut at| {
            // (the transmission is no part of where the radio is)
            at.state.ptt = None;
            at
        })
    }

    /// Once a frame: notes where the radio is for the rows heard now. While a tuning from here waits nothing is noted.
    pub(crate) fn note_dial(&mut self) {
        let history = &self.state.waterfall;
        let Some(row) = history.row_of(history.version()) else {
            self.wf_view.dial_log.clear();
            return;
        };
        if self.rig_pending.is_some() {
            return;
        }
        let at = self.axis_now().map(|mut at| {
            at.state.ptt = None;
            at
        });
        self.wf_view.dial_log.note(row, at);
    }

    /// The reading of then and of now, when both are there and the radio was elsewhere then.
    pub(crate) fn dial_moved(&self) -> Option<(AxisAt, AxisAt)> {
        let (then, now) = (self.axis_then()?, self.axis_now()?);
        then.elsewhere(&now).then_some((then, now))
    }

    /// The tone at which the signal seen at the tone `hz` of the picture is heard now: `hz` itself on the live picture, without a radio and when the radio
    /// has not moved; `None` when the radio's mode of now has no axis for the frequency of then.
    pub(crate) fn tone_now(&self, hz: f64) -> Option<f64> {
        let (Some(then), Some(mut now)) = (self.axis_then(), self.axis_now()) else {
            return Some(hz);
        };
        now.state.ptt = None;
        if then == now {
            return Some(hz);
        }
        crate::rig::radio_tone_of_rf(&now.state, &now.conv, then.rf(hz)?)
    }
}

#[cfg(test)]
mod tests;
