//! The "my callsign" alarm in the window: the logic is `cw_lang::alert` (shared with the web
//! page); the sound of the alarm is here.

pub use cw_lang::alert::*;
use cw_lang::owncall::OwnCallKind;

/// Something that can play an alarm beep (the sound card, or a stand-in in tests).
pub trait Sounder {
    /// Plays `pattern` at `volume` (0 to 1).
    fn play(&mut self, pattern: cw_audio::BeepPattern, volume: f32);
    /// Why nothing is heard any more (the device was unplugged), `None` while the output works.
    fn error(&self) -> Option<String> {
        None
    }
}

impl Sounder for cw_audio::Beeper {
    fn play(&mut self, pattern: cw_audio::BeepPattern, volume: f32) {
        cw_audio::Beeper::play(self, pattern, volume);
    }

    fn error(&self) -> Option<String> {
        cw_audio::Beeper::error(self).map(|e| e.text)
    }
}

/// Opens a sounder on an output device (`None` = default).
pub type SounderFactory = fn(Option<&str>) -> Result<Box<dyn Sounder>, String>;

/// The real factory: the sound card.
pub fn open_beeper(device: Option<&str>) -> Result<Box<dyn Sounder>, String> {
    cw_audio::Beeper::new(device)
        .map(|b| Box::new(b) as Box<dyn Sounder>)
        .map_err(|e| e.to_string())
}

/// The beep for an alarm of this kind: two tones for the exact one, one tone for the others.
pub fn pattern_for(kind: OwnCallKind) -> cw_audio::BeepPattern {
    match kind {
        OwnCallKind::Exact => cw_audio::BeepPattern::Exact,
        OwnCallKind::Near | OwnCallKind::Partial => cw_audio::BeepPattern::Soft,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pattern_depends_on_the_kind_of_alarm() {
        assert_eq!(
            pattern_for(OwnCallKind::Exact),
            cw_audio::BeepPattern::Exact
        );
        assert_eq!(pattern_for(OwnCallKind::Near), cw_audio::BeepPattern::Soft);
        assert_eq!(
            pattern_for(OwnCallKind::Partial),
            cw_audio::BeepPattern::Soft
        );
    }
}
