//! Common decoder interface.

use crate::consts::N_FEAT;
use crate::token::decode;

/// One feature frame.
pub type FeatFrame = [f32; N_FEAT];

/// A decoded character.
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedChar {
    /// Token id; never BLANK.
    pub token: u8,
    /// Stream time of the character in seconds.
    pub time_s: f64,
    /// Confidence in `0..=1`.
    pub confidence: f32,
    /// The runner-up token of the run of frames (`BLANK` = none): the most probable token other
    /// than the winner, `BLANK` and `SPACE` (T15.14). Only the neural decoder sets it.
    pub alt_token: u8,
    /// Mean probability of `alt_token` over the run (0.0 when there is none).
    pub alt_prob: f32,
    /// The space token was an RTTY carriage return or line feed (SPEC §17.4): a text view starts a new
    /// line after it. Only the RTTY receiver sets it; it is `false` everywhere else, and the measured
    /// text (the token) does not change.
    pub line_break: bool,
}

impl DecodedChar {
    /// A character without an alternative (the classic decoder, spaces, tests).
    pub fn new(token: u8, time_s: f64, confidence: f32) -> Self {
        DecodedChar {
            token,
            time_s,
            confidence,
            alt_token: crate::token::BLANK,
            alt_prob: 0.0,
            line_break: false,
        }
    }

    /// Not a character: the word before it was cut in the middle, because the program itself ended the reading there. No decoder gives it and no text has
    /// it; whoever collects the words of a channel forgets the one that is open.
    pub fn word_cut(time_s: f64) -> Self {
        DecodedChar::new(crate::token::BLANK, time_s, 0.0)
    }

    /// Whether this is [`DecodedChar::word_cut`].
    pub fn is_word_cut(&self) -> bool {
        self.token == crate::token::BLANK
    }

    /// A space the RTTY receiver decoded from a carriage return or line feed (`line_break`).
    pub fn line_break(time_s: f64, confidence: f32) -> Self {
        DecodedChar {
            line_break: true,
            ..DecodedChar::new(crate::token::SPACE, time_s, confidence)
        }
    }
}

/// What the neural decoder does with a prosign or `<ERR>` token below the confidence threshold
/// (T21.22).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProsignFallback {
    /// The token is dropped (variant A).
    Drop,
    /// The token is replaced by the most probable token of the same run of frames that is not
    /// a prosign, `BLANK` or `SPACE`; dropped when there is none (variant B).
    Alternative,
}

/// Optional rule against invented prosigns and `<ERR>` (T21.22, SPEC §10): a token written as
/// `<..>` is emitted only if its confidence is at least `min_conf`. Off by default everywhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProsignRule {
    /// Smallest confidence (`DecodedChar::confidence`) with which a prosign is kept.
    pub min_conf: f32,
    /// What replaces a token below it.
    pub fallback: ProsignFallback,
}

/// A corrected version of one finished transmission (decoding with context, T8.5).
///
/// The raw (greedy) text is always kept: the correction never replaces it silently.
#[derive(Clone, Debug, PartialEq)]
pub struct Revision {
    /// Time (decoder time, seconds) of the first frame of the transmission.
    pub t_start: f64,
    /// Time of the last frame of the transmission.
    pub t_end: f64,
    /// Greedy result.
    pub raw: String,
    /// Best hypothesis with context.
    pub ctx: String,
    /// The other hypotheses of the n-best list (not equal to `ctx`).
    pub alternatives: Vec<String>,
    /// Tokens of `raw`.
    pub raw_tokens: Vec<u8>,
    /// Tokens of `ctx`.
    pub ctx_tokens: Vec<u8>,
    /// The time (decoder time, seconds) of each of `ctx_tokens`, the one the network would give it, a little after the end of the
    /// character. Known only for the second opinion (`second`), empty otherwise.
    pub ctx_times: Vec<f64>,
    /// Whether `ctx` is the text of the second opinion, read from the sound (SPEC §35), and not the one of the context. It may be
    /// empty (nobody sent what the network wrote) and the same as `raw` (both decoders read the same).
    pub second: bool,
    /// Whether `ctx` begins with a space only because of a long silence before the transmission (SPEC §35, T67.23). What reads callsigns
    /// from the final text does without it.
    pub apart: bool,
}

/// A finished transmission of a decoder with context, revised or not (T10.4): its final text
/// (the revision when there is one, otherwise the greedy text).
#[derive(Clone, Debug, PartialEq)]
pub struct Transmission {
    /// Time (decoder time, seconds) of the first frame.
    pub t_start: f64,
    /// Time of the last frame.
    pub t_end: f64,
    /// The final text.
    pub text: String,
}

/// The memory of a channel (T38.4, stage 4): the callsign-shaped words of its finished
/// transmissions with their end times, oldest first. The times are seconds of the stream the
/// channel belongs to (the time base of the events), so that a memory can move to another
/// channel: [`ChannelMemory::shifted`] moves it to another time base.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChannelMemory {
    /// `(end time, word)`, oldest first.
    pub words: Vec<(f64, String)>,
}

impl ChannelMemory {
    /// The same memory with `delta_s` added to every end time (a move to another time base).
    pub fn shifted(mut self, delta_s: f64) -> Self {
        for (t, _) in &mut self.words {
            *t += delta_s;
        }
        self
    }

    /// True when the memory holds no word.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

/// How far the text of a channel is judged ([`ChannelDecoder::take_judged`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JudgedTo {
    /// The channel time (seconds) up to which every transmission is finished with.
    pub upto_s: f64,
    /// The ends of transmissions up to there that end a word too, the oldest first; each is told once. A transmission is over after 1.5 s without a
    /// letter, and a long sign of a slow station takes more than that. Only a decoder that reads a second time tells them.
    pub over_s: Vec<f64>,
}

/// One stretch of key-down of a decoder's key mask (T49.6), in the channel's own frame time (the time base of the decoded
/// characters before the channel's start is added).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyRun {
    /// Start of the first key-down feature frame (its centre minus half a frame step), seconds.
    pub t_start: f64,
    /// End of the last key-down feature frame (its centre plus half a frame step), seconds.
    pub t_end: f64,
}

/// A decoder for one channel. Consumes feature frames in order, emits characters.
pub trait ChannelDecoder: Send {
    /// Runs every later search of a finished transmission on the calling thread instead of one of its own (T44.36), so that the
    /// place of its revision among the events does not depend on the machine. A decoder without such a search does nothing.
    fn search_here(&mut self) {}

    /// `index` is the feature frame index (0, 1, 2, ...) since channel start.
    fn push_frame(&mut self, index: u64, frame: &FeatFrame, out: &mut Vec<DecodedChar>);
    /// Emit anything still pending (end of stream).
    fn flush(&mut self, out: &mut Vec<DecodedChar>);
    /// Current speed estimate, if the decoder has one.
    fn wpm(&self) -> Option<f32>;
    /// The speed for the eyes of the operator (T67.33f, SPEC §3.1); no rule of decoding reads it. The same as [`ChannelDecoder::wpm`]
    /// unless the decoder knows better; `None` rather than a number that what is heard does not bear out.
    fn shown_wpm(&self) -> Option<f32> {
        self.wpm()
    }
    /// Hands out the revisions made since the last call (decoders without context have none).
    fn take_revisions(&mut self, _out: &mut Vec<Revision>) {}
    /// The channel time (seconds, the time base of `Revision` and of the decoded characters) up to
    /// which the revision search has looked at everything and handed out its revisions, when it has
    /// moved since the last call (T48.3); `None` otherwise. Call it after
    /// [`ChannelDecoder::take_revisions`]. Only a neural decoder whose context cuts transmissions
    /// into segments (`ContextBuf::rolling`) has such a time; the default is `None` always.
    fn take_settled(&mut self) -> Option<f64> {
        None
    }
    /// The channel time (seconds) up to which every transmission is finished with: searched by the context, read a second time
    /// when it needs that (SPEC §35), and its revision handed out by [`ChannelDecoder::take_revisions`]; `Some` when it has moved since the last
    /// call, `None` otherwise (T67.16). Call it after `take_revisions`. Unlike [`ChannelDecoder::take_settled`] a decoder with a context has it
    /// also when it does not cut transmissions into segments; the default is `None` always. The end of a transmission is told when it is known
    /// whether its last word ended there too ([`JudgedTo::over_s`]).
    fn take_judged(&mut self) -> Option<JudgedTo> {
        None
    }
    /// The channel is about to be closed while others go on: [`ChannelDecoder::flush`] holds them up for nothing that is made elsewhere, and the
    /// text without it stays (T67.32). The default does nothing.
    fn hurry(&mut self) {}
    /// Waits for the context searches that have already started, so that their revisions and
    /// transmissions are ready for [`ChannelDecoder::take_revisions`] and
    /// [`ChannelDecoder::take_transmissions`] (T48.1). Makes the moment a revision is handed out
    /// independent of the load of the machine, which a measurement of the delay needs; it starts no
    /// search and changes no result. Nothing to wait for by default; no caller in the engine's own
    /// paths uses it.
    fn settle_context(&mut self) {}
    /// Hands out every transmission finished since the last call, revised or not (decoders
    /// without context have none).
    fn take_transmissions(&mut self, _out: &mut Vec<Transmission>) {}
    /// Capacity in bytes of growable internal buffers (for memory-bound tests).
    fn debug_buffer_bytes(&self) -> usize {
        0
    }
    /// Hands out the memory of the channel (T38.4, stage 4), with the end times on the channel's
    /// own time base (the time of the decoded characters minus the channel start); `None` when
    /// the decoder has no memory on. Call it after the channel is flushed: the searches still
    /// running are finished first.
    fn take_memory(&mut self) -> Option<ChannelMemory> {
        None
    }
    /// Gives the channel a memory (T38.4, stage 4) from another channel, with end times on the
    /// channel's own time base. Ignored when the memory is off.
    fn set_memory(&mut self, _memory: ChannelMemory) {}
    /// Turns the prosign rule on (`Some`) or off (`None`); only the neural decoder has one
    /// (T21.22). Applies to the characters emitted from now on.
    fn set_prosign_rule(&mut self, _rule: Option<ProsignRule>) {}
    /// Seconds from the last key-down of the decoder's key mask to the latest feature frame it was
    /// given, in the channel's own frame time (the time base of the decoded characters before the
    /// channel's start is added). `None` without a key mask (the classic decoder) and before the
    /// first key-down. T38.6: the word feed closes a word on this silence, not on the decoder's
    /// delay.
    fn key_silence_s(&self) -> Option<f64> {
        None
    }
    /// Starts (`true`) or stops (`false`) collecting the key-down stretches of the key mask for
    /// [`ChannelDecoder::take_key_runs`] (T49.6). Off by default; it only reads the key mask, so the characters, revisions and
    /// transmissions are the same with it on or off. A decoder without a key mask (the classic one) ignores it.
    fn set_key_runs(&mut self, _on: bool) {}
    /// Hands out the key-down stretches that ended since the last call, oldest first (none unless
    /// [`ChannelDecoder::set_key_runs`] turned the collecting on). A stretch is handed out when the key mask goes up again (or
    /// at [`ChannelDecoder::flush`]), so it comes a few milliseconds after the end of the element.
    fn take_key_runs(&mut self, _out: &mut Vec<KeyRun>) {}
    /// Keeps (`true`) or stops keeping a copy of the log-probability rows of every finished
    /// transmission for [`ChannelDecoder::take_rows`] (P2). Only the neural decoder with a context
    /// has such rows; off by default, and it changes no character, revision or transmission.
    fn set_keep_rows(&mut self, _keep: bool) {}
    /// Hands out the rows of the transmissions finished since the last call, oldest first
    /// (none unless [`ChannelDecoder::set_keep_rows`] turned the keeping on).
    fn take_rows(&mut self, _out: &mut Vec<TransmissionRows>) {}
    /// The sound (8 kHz) from which the frames that come next are made, without gaps from the start of the channel on, and the
    /// tone the channel listens at (Hz). Only a decoder that reads its transmissions a second time from the sound needs it
    /// (SPEC §35).
    fn push_sound(&mut self, _audio: &[f32], _tone_hz: f64) {}
    /// The sound is cut here (the dial of the radio was turned, samples are missing): the sound before and after does not belong
    /// together, so a transmission that is going on is not read a second time.
    fn sound_cut(&mut self) {}
    /// How many second readings were made with the knowledge of conversations that are not in English (SPEC §35, "Język rozmowy"); only a decoder
    /// that reads its transmissions a second time makes them.
    fn foreign_readings(&self) -> u64 {
        0
    }
    /// Why the decoder stopped for good (the model failed on a frame), handed out once; `None` while it works.
    fn take_error(&mut self) -> Option<String> {
        None
    }
}

/// The log-probability rows of one finished transmission of the neural decoder (T21.7, P2): what
/// the revision search of the context sees, for a caller that searches it itself.
#[derive(Clone, Debug, PartialEq)]
pub struct TransmissionRows {
    /// Output frame index of the first row (channel time: `timing::out_time`).
    pub start: u64,
    /// Output frame index of the last row.
    pub last: u64,
    /// `T x VOCAB` log-softmax rows.
    pub rows: Vec<f32>,
}

/// Join decoded characters into text (uses token::decode).
pub fn chars_to_string(chars: &[DecodedChar]) -> String {
    let tokens: Vec<u8> = chars.iter().map(|c| c.token).collect();
    decode(&tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dummy {
        n: u64,
    }

    impl ChannelDecoder for Dummy {
        fn push_frame(&mut self, index: u64, _f: &FeatFrame, out: &mut Vec<DecodedChar>) {
            self.n += 1;
            if index == 0 {
                out.push(DecodedChar::new(2, 0.0, 1.0));
            }
        }
        fn flush(&mut self, _out: &mut Vec<DecodedChar>) {}
        fn wpm(&self) -> Option<f32> {
            Some(20.0)
        }
    }

    #[test]
    fn trait_object() {
        let mut d: Box<dyn ChannelDecoder> = Box::new(Dummy { n: 0 });
        let mut out = Vec::new();
        d.push_frame(0, &[0.0; N_FEAT], &mut out);
        d.hurry();
        d.flush(&mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(d.wpm(), Some(20.0));
    }

    #[test]
    fn a_decoder_without_context_settles_nothing() {
        let mut d: Box<dyn ChannelDecoder> = Box::new(Dummy { n: 0 });
        d.push_frame(0, &[0.0; N_FEAT], &mut Vec::new());
        assert_eq!(d.take_settled(), None);
        assert_eq!(d.take_judged(), None);
    }

    #[test]
    fn a_decoder_without_rows_keeps_none() {
        let mut d: Box<dyn ChannelDecoder> = Box::new(Dummy { n: 0 });
        d.set_keep_rows(true);
        d.push_frame(0, &[0.0; N_FEAT], &mut Vec::new());
        let mut rows: Vec<TransmissionRows> = Vec::new();
        d.take_rows(&mut rows);
        assert!(rows.is_empty());
    }

    #[test]
    fn join() {
        let mk = |t| DecodedChar::new(t, 0.0, 1.0);
        let v = [mk(4), mk(18), mk(1), mk(45)];
        assert_eq!(chars_to_string(&v), "CQ <SK>");
    }
}
