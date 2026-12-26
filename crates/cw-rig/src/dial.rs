//! The dial of the radio, turned by hand (T39.36, decision of 2026-12-23): how far the tones of the band moved with it.

use crate::convert::{rule, Convention};
use crate::types::RigState;

/// A shorter way of the tones waits for the next reading, Hz: the tracks of the decoder go after it by themselves.
pub const DIAL_STEP_HZ: f64 = 5.0;
/// After a longer way nothing of the audio before it is left, Hz: the passband of a radio is not wider.
pub const DIAL_FAR_HZ: f64 = 3_000.0;
/// The other way round (CW and CW-R) the signal at the tone that is listened to is the same one when it moved by no more than this, Hz.
const DIAL_SAME_HZ: f64 = 20.0;
/// A turn up to this far is told from its first reading on, Hz: the frequency a radio transmits on in split is further away.
pub const DIAL_NEAR_HZ: f64 = 100.0;
/// With more than this between two readings nobody knows when the dial was turned, s: what was heard in the meantime can be of either place. They come
/// each 250 ms, and after one that failed there is a pause of 2 s.
pub const DIAL_GAP_S: f64 = 2.5;

/// What a turn of the dial did to the tones of the band.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Turned {
    /// All of them moved by this much, Hz.
    By(f64),
    /// None is where it was: the radio is somewhere else, or it hears the band the other way round.
    Away,
    /// They moved while no reading came ([`DIAL_GAP_S`]), so what is known of the stations fits no tone, and what was heard since is right.
    Unseen,
    /// The radio hears the band the other way round (CW and CW-R), and the station at the tone is still there: what was at the tone `f` is at this
    /// many Hz less `f` now.
    Mirrored(f64),
}

/// Where the dial of the radio was, to tell how the tones move when it is turned: with its own knob or by another program. What this program
/// sets it knows itself, so it forgets the place then ([`DialWatch::forget`]).
#[derive(Debug, Clone, Default)]
pub struct DialWatch {
    from: Option<RigState>,
    /// When a reading last told where the dial was, s.
    seen_s: f64,
    /// No reading came for too long since the dial was at `from`.
    unseen: bool,
    turning: bool,
}

impl DialWatch {
    /// The next reading begins anew: the program set the radio itself, or its sound was not the one listened to.
    pub fn forget(&mut self) {
        *self = DialWatch::default();
    }

    /// One new reading, taken at `at_s` on any clock that goes on. `tone_hz` is the one tone that is listened to, `None` with many. A radio that
    /// transmits, or does not say whether it does, can show the frequency it transmits on, and the reading right after it too: a turn further than
    /// [`DIAL_NEAR_HZ`] begins with two readings in a row away from where the dial was. While it transmits nothing of the band is heard, so nothing
    /// is missed.
    pub fn read(
        &mut self,
        now: &RigState,
        at_s: f64,
        tone_hz: Option<f64>,
        conv: &Convention,
    ) -> Option<Turned> {
        let turning = std::mem::take(&mut self.turning);
        let here = rule(now.mode, conv).ok().filter(|_| now.ptt.is_some());
        let (sign, at) = here?;
        let missed = at_s - std::mem::replace(&mut self.seen_s, at_s) > DIAL_GAP_S;
        let Some(from) = self.from else {
            self.from = Some(*now).filter(|r| r.ptt == Some(false));
            return None;
        };
        self.unseen |= missed;
        if now.ptt == Some(true) {
            return None;
        }
        // where the signal that was heard at the tone is heard now
        let tone = tone_hz.unwrap_or(conv.pitch_hz);
        let (sign_before, at_before) = rule(from.mode, conv).ok()?;
        let rf = from.freq_hz + sign_before * (tone - at_before);
        let moved = at + sign * (rf - now.freq_hz) - tone;
        let reversed = sign * sign_before < 0.0;
        if !reversed && moved.abs() < DIAL_STEP_HZ {
            self.unseen = false;
            return None;
        }
        self.turning = true;
        let near = !reversed && !self.unseen && moved.abs() <= DIAL_NEAR_HZ;
        if !near && !turning {
            return None;
        }
        self.from = Some(*now);
        let same = moved.abs() <= DIAL_SAME_HZ;
        if std::mem::take(&mut self.unseen) {
            return (reversed || !same).then_some(Turned::Unseen);
        }
        Some(match (reversed, tone_hz) {
            (true, Some(_)) if same => Turned::Mirrored(2.0 * tone + moved),
            (false, _) if moved.abs() <= DIAL_FAR_HZ => Turned::By(moved),
            _ => Turned::Away,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::DisplayKind;
    use crate::types::RigMode;

    const CONV: Convention = Convention {
        display: DisplayKind::Signal,
        pitch_hz: 600.0,
    };

    fn at(freq_hz: f64, mode: RigMode, ptt: Option<bool>) -> RigState {
        RigState { freq_hz, mode, ptt }
    }

    /// The answers to CW readings at these frequencies above 14 MHz, 250 ms apart, the radio receiving.
    fn cw(watch: &mut DialWatch, hz: &[f64]) -> Vec<Option<Turned>> {
        hz.iter()
            .map(|f| next(watch, &at(14e6 + f, RigMode::Cw, Some(false)), Some(600.0)))
            .collect()
    }

    /// The answer to a reading 250 ms after the last one.
    fn next(watch: &mut DialWatch, now: &RigState, tone: Option<f64>) -> Option<Turned> {
        let at_s = watch.seen_s + 0.25;
        watch.read(now, at_s, tone, &CONV)
    }

    #[test]
    fn a_turn_moves_the_tones_by_the_whole_way_the_other_way() {
        use Turned::By;
        let mut w = DialWatch::default();
        // the first reading says where it is, and a turn is told as it goes
        let got = cw(&mut w, &[25_000.0, 25_000.0, 25_040.0, 25_090.0, 25_120.0]);
        let want = [-40.0, -50.0, -30.0].map(|hz| Some(By(hz)));
        assert_eq!(got, [None, None, want[0], want[1], want[2]]);
        // it stands, then goes back
        let got = cw(&mut w, &[25_120.0, 25_060.0, 25_000.0]);
        assert_eq!(got, [None, Some(By(60.0)), Some(By(60.0))]);
        // small steps add up until they are worth telling
        let got = cw(&mut w, &[25_000.0, 25_002.0, 25_004.0, 25_006.0, 25_008.0]);
        assert_eq!(got, [None, None, None, Some(By(-6.0)), None]);
        // a further one waits for the next reading, and is told whole
        let got = cw(&mut w, &[25_006.0, 25_107.0, 25_150.0, 25_150.0]);
        assert_eq!(got, [None, None, Some(By(-144.0)), None]);
    }

    #[test]
    fn one_reading_of_the_transmit_frequency_is_no_turn() {
        let mut w = DialWatch::default();
        cw(&mut w, &[25_000.0]);
        let up = 14_030_000.0;
        for ptt in [Some(true), None, Some(true)] {
            let now = at(up, RigMode::Cw, ptt);
            assert_eq!(next(&mut w, &now, Some(600.0)), None, "{ptt:?}");
        }
        // the transmission has just ended: this frequency was read a moment before
        assert_eq!(cw(&mut w, &[30_000.0, 25_000.0, 25_000.0]), [None; 3]);
    }

    #[test]
    fn a_long_way_leaves_nothing_of_the_tones() {
        let mut w = DialWatch::default();
        let got = cw(&mut w, &[25_000.0, 28_001.0, 28_001.0, 28_001.0]);
        assert_eq!(got, [None, None, Some(Turned::Away), None]);
        // the place it went to is the one the next turn begins at
        assert_eq!(
            cw(&mut w, &[28_051.0, 28_051.0]),
            [Some(Turned::By(-50.0)), None]
        );
    }

    #[test]
    fn the_sideband_gives_the_direction() {
        for (mode, want) in [
            (RigMode::CwR, 300.0),
            (RigMode::Lsb, 300.0),
            (RigMode::Usb, -300.0),
        ] {
            let mut w = DialWatch::default();
            let got: Vec<_> = [7_030_000.0, 7_030_300.0, 7_030_300.0]
                .iter()
                .map(|f| next(&mut w, &at(*f, mode, Some(false)), None))
                .collect();
            assert_eq!(got, [None, None, Some(Turned::By(want))], "{mode:?}");
        }
        // a sideband radio shows the carrier: in CW the same display means the signal at the pitch, 600 Hz lower on the band
        let mut w = DialWatch::default();
        next(&mut w, &at(7_030_000.0, RigMode::Usb, Some(false)), None);
        let cw = at(7_030_000.0, RigMode::Cw, Some(false));
        next(&mut w, &cw, None);
        assert_eq!(next(&mut w, &cw, None), Some(Turned::By(600.0)));
    }

    #[test]
    fn the_other_way_round_only_the_station_at_the_pitch_stays() {
        use Turned::{Away, Mirrored};
        for (tone, moved, want) in [
            (Some(600.0), 0.0, Mirrored(1200.0)),
            (Some(600.0), 12.0, Mirrored(1212.0)),
            (Some(600.0), 30.0, Away),
            (Some(700.0), 0.0, Away),
            (None, 0.0, Away),
        ] {
            let mut w = DialWatch::default();
            next(&mut w, &at(7_030_000.0, RigMode::Cw, Some(false)), tone);
            let rev = at(7_030_000.0 + moved, RigMode::CwR, Some(false));
            let got = [next(&mut w, &rev, tone), next(&mut w, &rev, tone)];
            assert_eq!(got, [None, Some(want)], "{tone:?} {moved}");
            // a signal 100 Hz above the first one is heard 100 Hz below it now
            if let Mirrored(c) = want {
                let tone = |mode, hz: f64| {
                    let (sign, at) = rule(mode, &CONV).unwrap();
                    at + sign * (7_030_100.0 - hz)
                };
                let (before, now) = (tone(RigMode::Cw, 7_030_000.0), tone(rev.mode, rev.freq_hz));
                assert!((c - before - now).abs() < 1e-6, "{before} {now}");
            }
            assert_eq!(next(&mut w, &rev, tone), None, "once");
        }
    }

    #[test]
    fn a_turn_that_no_reading_showed_is_told_as_one() {
        use Turned::{By, Unseen};
        // (seconds without a reading, the way of the dial in them, the answer)
        for (gap_s, way, want) in [
            (2.4, 300.0, Some(By(-300.0))),
            (2.6, 300.0, Some(Unseen)),
            (3600.0, 50_000.0, Some(Unseen)),
            (2.6, 21.0, Some(Unseen)),
            // the station is as good as where it was
            (2.6, 12.0, None),
            (2.6, 0.0, None),
        ] {
            let mut w = DialWatch::default();
            cw(&mut w, &[25_000.0, 25_000.0]);
            let there = at(14_025_000.0 + way, RigMode::Cw, Some(false));
            let from_s = w.seen_s;
            let mut read = |s: f64| w.read(&there, from_s + s, Some(600.0), &CONV);
            assert_eq!(
                [read(gap_s), read(gap_s + 0.25)],
                [None, want],
                "{gap_s} {way}"
            );
            // from there on a turn is seen as ever
            let hz = [way, way + 40.0, way + 40.0].map(|x| 25_000.0 + x);
            let got = cw(&mut w, &hz);
            assert_eq!(got, [None, Some(By(-40.0)), None], "{gap_s} {way}");
        }
        // the band is not heard while the radio transmits, and nothing is missed then; without its PTT nobody knows
        for (ptt, want) in [(Some(true), By(-300.0)), (None, Unseen)] {
            let mut w = DialWatch::default();
            cw(&mut w, &[25_000.0]);
            let from_s = w.seen_s;
            for i in 1..40 {
                let now = at(14_030_000.0, RigMode::Cw, ptt);
                let at_s = from_s + 0.25 * f64::from(i);
                assert_eq!(w.read(&now, at_s, Some(600.0), &CONV), None);
            }
            let there = at(14_025_300.0, RigMode::Cw, Some(false));
            let mut read = |s: f64| w.read(&there, from_s + s, Some(600.0), &CONV);
            assert_eq!([read(10.0), read(10.25)], [None, Some(want)], "{ptt:?}");
        }
    }

    #[test]
    fn a_mode_without_tones_and_a_forgotten_place() {
        let mut w = DialWatch::default();
        cw(&mut w, &[25_000.0]);
        // another mode in between: the way is still the one since the last CW reading
        let fm = at(14_100_000.0, RigMode::Other, Some(false));
        assert_eq!(next(&mut w, &fm, None), None);
        assert_eq!(
            cw(&mut w, &[25_200.0, 25_200.0]),
            [None, Some(Turned::By(-200.0))]
        );
        w.forget();
        assert_eq!(cw(&mut w, &[25_500.0, 25_500.0]), [None, None]);
    }
}
