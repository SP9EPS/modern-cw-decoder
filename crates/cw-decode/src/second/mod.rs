//! The second reading of a transmission that is over (SPEC §35): a decoder built from a model of the transmitter and of the
//! channel, for transmissions of which the network is not sure ([`is_sure`]).
//!
//! It knows how Morse code is built: the lengths of the elements, the speed, the level and the steady phase of a tone, and it
//! looks for the text that explains the sound best, with the help of a character model, a list of callsigns and a small voice
//! of the network. It has no weights of its own. A reader has no state between two clips.
//!
//! ```
//! use cw_decode::second::{CallTree, SecondConfig, SecondReader};
//! use cw_lang::CharTable;
//! use std::sync::Arc;
//!
//! let table = Arc::new(CharTable::every_letter());
//! let calls = Arc::new(CallTree::new(["SP5ABC", "K1ABC"]));
//! let reader = SecondReader::new(SecondConfig::default(), table, calls)?;
//! let clip = reader.prepare(&vec![0.0; 8000], 600.0)?;
//! // the network would listen at 600 Hz + clip.offset_hz()
//! assert_eq!(reader.read(&clip, &[], "", None)?.text, "");
//! # Ok::<(), cw_decode::DecodeError>(())
//! ```

mod batch;
mod beside;
mod breaks;
mod calls;
mod code;
mod coherent;
mod config;
mod copies;
mod desk;
mod evidence;
mod fist;
mod glued;
mod heard;
mod keying;
mod keys;
mod language;
mod level;
mod live;
mod net;
mod pace;
mod receiver;
mod signal;
mod slow;
mod spectra;
mod starts;
mod tidy;
mod tongue;
mod tracks;
mod words;

pub use calls::{CallTree, Chances};
pub(crate) use code::dots;
pub use config::{Channel, SecondConfig};
pub use desk::Desk;
pub(crate) use glued::before_thanks;
pub use heard::HeardCalls;
pub use live::MANY_WAIT;
pub(crate) use live::{End, Job, Sound, Trust};
pub(crate) use slow::Border;
pub use words::WordTree;

use crate::error::DecodeError;
use batch::NOTHING;
use beside::Side;
use calls::Beside;
use code::Code;
use coherent::{Coherent, Path, Place, Room};
use cw_core::consts::{FS, VOCAB};
use cw_core::token::SPACE;
use cw_lang::CharTable;
use evidence::Evidence;
use fist::{
    classes, durations, lattice, speeds, speeds_at, Durations, Elements, Fist, ANYBODY, MACHINE,
};
use keying::Keying;
use language::{Language, Talk};
use level::{signal_floor, LevelTrack, Mark};
use net::NetVoice;
use receiver::{is_cut, noise_behind};
use signal::{
    baseband, low_pass, noise_level, noise_track, rotate, tone_offset, Bank, Banks, Cx, FB,
};
use spectra::{tones, without_carriers, Tones};
use std::borrow::Cow;
use std::cell::Cell;
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

/// The mean confidence of the raw characters from which on the text of the network stays.
pub const SURE: f64 = 0.97;
/// Sound that a clip needs before and after the transmission (s).
pub const MARGIN_S: f64 = 1.5;
/// A shorter clip gives no text (s).
pub const MIN_CLIP_S: f64 = 0.5;

/// Relative step between two speeds of the coarse pass.
const COARSE_STEP: f64 = 0.08;
/// The other passes look at the speeds of the pass before with this margin.
const SLOWER: f64 = 0.86;
const FASTER: f64 = 1.16;
/// The relative change of the speed that costs `tempo_cost` there.
const TEMPO_CHANGE: f64 = 0.04;
/// A mark is as strong as the strongest one within this time (s).
const STRONG_S: f64 = 0.5;

/// Whether the network is sure of its text. `mean` = mean confidence of its raw characters without spaces, 0 without any.
pub fn is_sure(mean: f64) -> bool {
    mean >= SURE
}

/// A clip ready to be read: the channel around the tone of the station, without carriers.
#[derive(Clone, Debug)]
pub struct Prepared {
    b: Vec<Cx>,
    tones: Tones,
    noise: Noise,
    tone_hz: f64,
    offset_hz: f64,
}

/// The noise of a clip.
#[derive(Clone, Debug)]
enum Noise {
    /// Its usual level; it is the same beside the channel ([`noise_track`]).
    Flat(f64),
    /// Behind the CW filter of a receiver: its variance at every sample ([`noise_behind`]).
    Behind(Vec<f64>),
    /// Behind a filter so narrow that nothing tells it.
    Unknown,
}

impl Prepared {
    /// Whether the clip can be read. Behind a very narrow filter (about 100 Hz) there is no noise beside the station by which a dot could be told from
    /// noise: the text of the network stays.
    pub fn is_readable(&self) -> bool {
        !matches!(self.noise, Noise::Unknown)
    }

    /// How far the tone of the station lies above the given one (Hz): the network has to listen there.
    pub fn offset_hz(&self) -> f64 {
        self.offset_hz
    }
}

/// A decoded character.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SecondChar {
    /// The token (SPEC §2).
    pub token: u8,
    /// Start of the first mark and end of the last one (s from the start of the clip).
    pub start_s: f64,
    /// See `start_s`.
    pub end_s: f64,
    /// How much better the character explains the sound than noise alone (nats).
    pub evidence: f64,
    /// Speed (WPM).
    pub wpm: f64,
    /// Level of the tone at the end of the character: amplitude in the channel (dB; a tone of full scale in the sound has −6).
    pub level_db: f64,
    /// Tone (Hz).
    pub tone_hz: f64,
    /// Whether a word begins with it.
    pub starts_word: bool,
    /// Whether a transmission begins with it: a longer break lies before it.
    pub starts_transmission: bool,
}

/// What the second reading found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    /// The text, with a space between two words.
    pub text: String,
    /// Its characters.
    pub chars: Vec<SecondChar>,
    /// How much better the best path explains the sound than noise alone (nats), 0 without a text.
    pub score: f64,
    /// Class of the operator (SPEC §35, "Operator i czasy").
    pub class: usize,
    /// How many possible marks all searches have weighed: a measure of their time that is the same on every computer.
    pub weighed: usize,
    /// Where another station beside ours was taken out of the sound: the tones of both (Hz).
    pub apart_hz: Option<[f64; 2]>,
}

/// A path that a run of all passes found.
#[derive(Default)]
struct Found {
    score: f64,
    chars: Vec<SecondChar>,
    class: usize,
}

/// What the coarse pass tells about the passes from a higher speed on: the highest speed of its best path (0 = no further look), and the
/// score of that path (nats).
struct Coarse {
    fastest: f64,
    score: f64,
}

/// What an earlier part of the same transmission has told about its station ([`crate::context::ContextBuf::in_parts`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Station {
    /// Its speed (WPM).
    wpm: f64,
    /// The class of its operator.
    class: usize,
}

/// A part whose station is at least this fast, compared with the part before, is not looked at from a higher speed on.
const AS_FAST: f64 = 0.8;

/// A clip as the passes need it: the samples of the channel, their noise variance and the level over time, what the network says
/// about it and what is known about texts; how many operators besides the likeliest one get a final pass; the marks that the searches have
/// weighed so far.
struct Work<'a> {
    b: &'a [Cx],
    v: &'a [f64],
    level: LevelTrack<'a>,
    net: NetVoice,
    language: Language<'a>,
    others: usize,
    weighed: Cell<usize>,
    /// The station, when a part before the clip has told it.
    station: Option<Station>,
}

impl Work<'_> {
    /// Whether the clip has taken so much work that no further search may begin.
    fn is_enough(&self, cfg: &SecondConfig) -> bool {
        self.weighed.get() as f64 >= cfg.marks_per_s * self.b.len() as f64 / FB
    }

    /// The evidence of all marks on a lattice of `h` samples at the level that the `marks` tell (none = not known).
    fn evidence(
        &self,
        marks: &[Mark],
        h: usize,
        lengths: &[Vec<Durations>],
        cfg: &SecondConfig,
    ) -> Evidence {
        let amp = self.level.amplitude(marks);
        Evidence::new(self.b, self.v, &amp, h, lengths, cfg)
    }
}

/// The speed of a text (WPM): the median of its characters; `None` without one.
fn speed(chars: &[SecondChar]) -> Option<f64> {
    let mut all: Vec<f64> = chars.iter().map(|c| c.wpm).collect();
    all.sort_by(f64::total_cmp);
    all.get(all.len() / 2).copied()
}

/// Reads transmissions a second time.
pub struct SecondReader {
    cfg: SecondConfig,
    table: Arc<CharTable>,
    calls: Arc<CallTree>,
    talk: Option<Talk>,
    code: Code,
    classes: [Fist; 5],
    banks: Banks,
    tones: Bank,
    side: Side,
    /// The tables for [`SecondReader::without_other`].
    two_tones: keys::Tones,
    turns: Option<live::Turns>,
    desk: Option<Arc<Desk>>,
    /// What tells it from another reader ([`Desk`]); made when it is first asked for.
    mark: OnceLock<u64>,
    /// The last list with callsigns beside it (T67.65): [`SecondReader::beside`].
    beside: Mutex<Option<Arc<Beside>>>,
    /// What it knows about conversations that are not in English.
    foreign: tongue::Foreign,
}

impl SecondReader {
    /// A reader with a character model and a list of callsigns. A setting out of its range is an error.
    pub fn new(
        cfg: SecondConfig,
        table: Arc<CharTable>,
        calls: Arc<CallTree>,
    ) -> Result<SecondReader, DecodeError> {
        cfg.check()?;
        Ok(SecondReader {
            table,
            calls,
            talk: None,
            code: Code::new(),
            classes: classes(),
            banks: Banks::new(cfg.tone_search_hz),
            tones: tones(),
            side: Side::new(),
            two_tones: keys::Tones::new(),
            turns: None,
            desk: None,
            mark: OnceLock::new(),
            beside: Mutex::default(),
            foreign: tongue::Foreign::default(),
            cfg,
        })
    }

    /// The reader knows conversations as well (SPEC §35, "Rozmowy"): a text is one with the chance `p_talk`, until its words tell more. `table` =
    /// the character model of conversations, `words` = their ordinary words ([`WordTree::default`] = no list).
    pub fn with_talk(mut self, table: Arc<CharTable>, words: Arc<WordTree>) -> SecondReader {
        self.talk = Some(Talk {
            table,
            words,
            english: None,
        });
        self.mark = OnceLock::new();
        self
    }

    /// The list with the callsigns `calls` (tokens) beside it (T67.65): the one that was made last when these are the same, otherwise a new one.
    fn beside(&self, calls: &[Vec<u8>]) -> Arc<Beside> {
        let mut calls = calls.to_vec();
        calls.sort();
        calls.dedup();
        let mut last = self.beside.lock().unwrap_or_else(PoisonError::into_inner);
        match &*last {
            Some(b) if b.calls() == calls => Arc::clone(b),
            _ => Arc::clone(last.insert(Arc::new(Beside::of(&self.calls, &calls)))),
        }
    }

    /// The tree of the callsigns for a clip: the list, or the one with callsigns beside it to which the chances belong.
    fn tree<'a>(&'a self, chances: Option<&'a Chances>) -> &'a CallTree {
        chances.map_or(&self.calls, |c| c.tree(&self.calls))
    }

    /// What it knows about texts, with the chances of the callsigns for a clip.
    fn language<'a>(&'a self, chances: Option<&'a Chances>) -> Language<'a> {
        Language::new(
            &self.table,
            self.tree(chances),
            chances,
            self.talk.as_ref(),
            &self.cfg,
        )
    }

    /// Limits the readings of the channels that share this reader ([`crate::NeuralDecoder::with_second`]) to `at_once` at the same
    /// time. A transmission whose turn has not come within `wait` stays as the network and its context read it, so that the
    /// second readings take only a part of the processor. [`SecondReader::read`] itself does not wait.
    pub fn in_turns(mut self, at_once: usize, wait: Duration) -> SecondReader {
        self.turns = Some(live::Turns::new(at_once, wait));
        self
    }

    /// Whether it reads for channels on the air: on threads, some of them in turns, or in another worker. There a reading may come too late; a file or a
    /// measurement waits for each. `None`: it does not; else whether it reads on threads.
    pub(crate) fn is_live(&self) -> Option<bool> {
        let on_threads = self.turns.is_some();
        (on_threads || self.desk.is_some()).then_some(on_threads && self.desk.is_none())
    }

    /// A text (tokens) of which the network is sure ([`is_sure`]) was heard on a channel and ended at `at_s`: its callsigns are
    /// likely to come again. The other channels know it after [`HeardCalls::share`].
    pub fn hear(&self, heard: &mut HeardCalls, text: &[u8], at_s: f64) {
        heard.hear(&self.calls, text, at_s);
    }

    /// The chances of the callsigns for the next reading on a channel; `None` = all the same.
    pub fn expect(&self, heard: &HeardCalls) -> Option<Chances> {
        heard.chances(&self.calls, &self.cfg)
    }

    /// Takes the channel out of the sound: `audio` at 8 kHz holds the transmission and [`MARGIN_S`] before and after it,
    /// `tone_hz` is its tone within `tone_search_hz`. A clip longer than `max_clip_s` is an error.
    pub fn prepare(&self, audio: &[f32], tone_hz: f64) -> Result<Prepared, DecodeError> {
        let longest = (self.cfg.max_clip_s * f64::from(FS)) as usize;
        if audio.len() > longest {
            return Err(DecodeError::BadLength {
                what: "audio of the second reading (samples, at most)",
                expected: longest,
                found: audio.len(),
            });
        }
        if !(0.0..=f64::from(FS) / 2.0).contains(&tone_hz) {
            return Err(DecodeError::Setting {
                name: "tone_hz",
                value: tone_hz,
            });
        }
        if (audio.len() as f64) < MIN_CLIP_S * f64::from(FS) {
            return Ok(Prepared {
                b: Vec::new(),
                tones: Tones::new(&[], &self.tones),
                noise: Noise::Flat(0.0),
                tone_hz,
                offset_hz: 0.0,
            });
        }
        let mut clip = self.prepare_channel(baseband(audio, tone_hz), tone_hz);
        if is_cut(audio, tone_hz) {
            let still = rotate(&clip.b, |_| clip.offset_hz);
            clip.noise = noise_behind(&still, &self.banks).map_or(Noise::Unknown, Noise::Behind);
        }
        Ok(clip)
    }

    /// [`SecondReader::prepare`] for the channel around `tone_hz`, with the same noise all the time.
    fn prepare_channel(&self, mut b: Vec<Cx>, tone_hz: f64) -> Prepared {
        let mut noise = noise_level(&b, &self.banks);
        let (rest, tones) = without_carriers(&b, self.cfg.carriers, noise, &self.tones);
        if let Some(rest) = rest {
            b = rest;
            noise = noise_level(&b, &self.banks);
        }
        Prepared {
            offset_hz: tone_offset(&b, &self.banks),
            b,
            tones,
            noise: Noise::Flat(noise),
            tone_hz,
        }
    }

    /// Whether another station sends in these rows of the clip at the same time as ours and close to it (SPEC §35, "Obca stacja obok").
    fn has_other_station(&self, clip: &Prepared, rows: [usize; 2]) -> bool {
        let noise = match &clip.noise {
            Noise::Flat(level) => *level,
            Noise::Behind(v) => v.iter().sum::<f64>() / v.len().max(1) as f64,
            Noise::Unknown => return false,
        };
        // 16 ms a row, 500 samples a second
        let part = rows.map(|row| 8 * row);
        self.side.is_there(&clip.b, part, clip.offset_hz, noise)
    }

    /// The clip from the sample `from` of its channel on, without another station that sends close to ours at the same time, and the tones of both (Hz).
    /// `near_hz` = about where they are, 0 = not known; `part` = the samples in which both have to send; `is_there` = [`Side::is_there`] has seen one.
    /// `None` when it is not clear that there are two.
    fn without_other(
        &self,
        clip: &Prepared,
        near_hz: [f64; 2],
        part: [usize; 2],
        from: usize,
        is_there: bool,
    ) -> Option<(Prepared, [f64; 2])> {
        let Noise::Flat(noise) = clip.noise else {
            return None;
        };
        let near = near_hz.map(|hz| (hz > 0.0).then_some(hz - clip.tone_hz));
        let seen_in = (!is_there).then_some(part);
        let tones = keys::pair(&self.two_tones, &clip.b, near, seen_in, noise)?;
        if ((clip.b.len().saturating_sub(from)) as f64) < MIN_CLIP_S * FB {
            return None;
        }
        let early = from.saturating_sub(keys::EDGE);
        let b = clip.b.get(early..)?;
        let rest = keys::without(b, tones, noise, part.map(|n| n.saturating_sub(early)))?;
        // the channel may have followed the other one
        let rest = rotate(rest.get(from - early..)?, |_| tones.ours);
        let tones_hz = [tones.ours, tones.other].map(|hz| clip.tone_hz + hz);
        Some((self.prepare_channel(rest, tones_hz[0]), tones_hz))
    }

    /// Reads a clip. `net` = log-probabilities of the network for the sound of the clip at its tone, rows of [`VOCAB`] values
    /// for every 16 ms (none = without a network); `first` = the text that the program has for the transmission: that of the
    /// context, or the raw one; `chances` = those of the callsigns ([`SecondReader::expect`]). Without [`Prepared::is_readable`] there is no text.
    pub fn read(
        &self,
        clip: &Prepared,
        net: &[f32],
        first: &str,
        chances: Option<&Chances>,
    ) -> Result<Reading, DecodeError> {
        self.read_part(clip, net, first, chances, [true, false], None)
    }

    /// [`SecondReader::read`] for a clip that may end inside a transmission: `ends` = whether its last word is over. `by_hand` = only a
    /// text keyed by hand is asked for: when it is clear that a machine sent it, the final pass is saved and there is no text. `station` = what
    /// the part before it has told, which saves work.
    fn read_part(
        &self,
        clip: &Prepared,
        net: &[f32],
        first: &str,
        chances: Option<&Chances>,
        [ends, by_hand]: [bool; 2],
        station: Option<Station>,
    ) -> Result<Reading, DecodeError> {
        if !net.len().is_multiple_of(VOCAB) {
            return Err(DecodeError::BadLength {
                what: "log-probabilities for the second reading (whole rows)",
                expected: net.len() / VOCAB * VOCAB,
                found: net.len(),
            });
        }
        if clip.b.is_empty() {
            return Ok(Reading::default());
        }
        let cfg = &self.cfg;
        let b = rotate(&clip.b, |_| clip.offset_hz);
        let v = match &clip.noise {
            Noise::Flat(level) => Cow::Owned(noise_track(&b, *level, &self.banks)),
            Noise::Behind(v) => Cow::Borrowed(v),
            Noise::Unknown => return Ok(Reading::default()),
        };
        // the tone may change inside the clip (another station, a transmitter that jumps), and other tones are no noise
        let spectra = clip.tones.around(clip.offset_hz);
        let mut drift = spectra.path(&v, cfg);
        let v = spectra.other_tones(&v, &mut drift, clip.offset_hz, cfg);
        let b = if drift.iter().any(|f| *f != 0.0) {
            rotate(&b, |i| drift[i])
        } else {
            b
        };
        let b = low_pass(&b, cfg.channel_hz);
        let v = signal_floor(&b, &v, cfg.rho, cfg.rho_near);

        let work = Work {
            b: &b,
            v: &v,
            level: LevelTrack::new(&b, &v, cfg.p_off, cfg.qsb_db),
            net: NetVoice::new(net, cfg),
            language: self.language(chances),
            others: match clip.noise {
                Noise::Behind(_) => cfg.others_behind,
                _ => cfg.others,
            },
            weighed: Cell::new(0),
            station,
        };
        let (mut found, mut coarse) = self.passes(&work, cfg.wpm_lo, by_hand, f64::MIN);
        let least = coarse.score - cfg.restart_loss * b.len() as f64 / FB;
        // the station is as fast as before: nobody took a fast one for a slow one
        let is_known =
            station.is_some_and(|s| speed(&found.chars).is_some_and(|w| w >= AS_FAST * s.wpm));
        for &from in &cfg.restarts_wpm {
            // a slow text may be made of the letters of a fast one
            if is_known || coarse.fastest == 0.0 || coarse.fastest >= from || work.is_enough(cfg) {
                break;
            }
            let faster;
            (faster, coarse) = self.passes(&work, from, by_hand, least);
            if coarse.score >= least && faster.score > found.score {
                found = faster;
            }
        }

        let mut chars = found.chars;
        let tone = clip.tone_hz + clip.offset_hz;
        for c in &mut chars {
            let i = ((c.start_s + c.end_s) / 2.0 * FB) as usize;
            c.tone_hz = tone + drift.get(i).copied().unwrap_or(0.0);
        }
        tidy::drop_cut(&mut chars, b.len() as f64 / FB);
        tidy::drop_unkeyed(&b, &v, cfg.evm, &mut chars);
        tidy::drop_unheard(&work.net, cfg, &mut chars);
        tidy::drop_ghosts(&mut chars, cfg.ghost);
        // `A` and `I` are words of a conversation, and so is the `M` of `20 M`
        let talk = self.talk.as_ref().filter(|_| cfg.by_hand);
        let is_word = |letter: u8, after_number: bool| {
            let is_unit = after_number && cw_core::token::decode(&[letter]) == "M";
            talk.is_some_and(|t| is_unit || t.words.contains(&[letter]))
        };
        tidy::drop_stray(&work.net, cfg.stray, is_word, ends, &mut chars);
        if let Noise::Behind(noise) = &clip.noise {
            tidy::drop_pauses(&mut chars, noise);
        }
        tidy::mend_errors(&work.net, &mut chars);
        tidy::join_errors(&mut chars);
        let calls = self.tree(chances);
        tidy::keep_known(calls, first, &mut chars);
        if let (Some(talk), true) = (&self.talk, cfg.by_hand && found.class != MACHINE) {
            tidy::keep_whole(calls, &talk.words, first, &mut chars);
        }
        let odds = |token, t| match clip.noise {
            Noise::Behind(_) => starts::odds_behind(|s| work.net.odds_before(s, t), token),
            _ => work.net.odds_before(token, t),
        };
        let whole = [true, ends];
        starts::mend(&work.language, calls, odds, first, cfg, whole, &mut chars);
        if cfg.divide {
            glued::divide(calls, whole, &mut chars);
        }
        Ok(Reading {
            text: tidy::text(&chars),
            chars,
            score: found.score,
            class: found.class,
            weighed: work.weighed.get(),
            apart_hz: None,
        })
    }

    /// The text (tokens) of a transmission of which the network is sure ([`is_sure`]), with the callsigns put right whose first
    /// sign lost its start (SPEC §35, "Znak bez początku pierwszej litery"), and with a space between words that were written without one
    /// (SPEC §35, "Słowa sklejone"); `None` = it stays as it is. `net` = the rows of the
    /// network as for [`SecondReader::read`], those before the transmission among them; it begins with the row `from`.
    /// `chances` = those of the callsigns; `behind` = the sound comes through the CW filter of a receiver ([`SecondReader::is_behind_filter`]).
    pub fn put_right(
        &self,
        net: &[f32],
        from: usize,
        text: &[u8],
        chances: Option<&Chances>,
        behind: bool,
    ) -> Option<Vec<u8>> {
        let whole = [!starts::is_joined(net, from), true];
        self.put_right_part(net, from, text, chances, whole, behind)
    }

    /// Whether the CW filter of a receiver ends near a station at `tone_hz` in this sound (8 kHz): SPEC §35, "Za filtrem odbiornika".
    pub fn is_behind_filter(audio: &[f32], tone_hz: f64) -> bool {
        is_cut(audio, tone_hz)
    }

    /// [`SecondReader::put_right`] for a part of a transmission. `whole` = whether its first word begins in it, and whether its last
    /// one ends in it: a word that was cut stays as it is.
    fn put_right_part(
        &self,
        net: &[f32],
        from: usize,
        text: &[u8],
        chances: Option<&Chances>,
        whole: [bool; 2],
        behind: bool,
    ) -> Option<Vec<u8>> {
        let mended = self.mend_starts(net, from, text, chances, whole, behind);
        let text = mended.as_deref().unwrap_or(text);
        self.divided(text, whole).or(mended)
    }

    /// The text (tokens) with a space between words that were written without one (SPEC §35, "Słowa sklejone"); `None` = there are no such
    /// words. `whole` as for [`SecondReader::put_right_part`].
    fn divided(&self, text: &[u8], whole: [bool; 2]) -> Option<Vec<u8>> {
        if !self.cfg.divide {
            return None;
        }
        glued::divided(&self.calls, whole, text)
    }

    /// Whether a space is missing beside a `=` of `text`, whose first word begins with `before` (SPEC §35, "Słowa sklejone").
    fn has_glued_break(&self, before: &[u8], text: &[u8]) -> bool {
        self.cfg.divide && breaks::is_glued(&self.calls, before, text)
    }

    /// Whether a space is missing between `before` and `after` because of a `=` beside it.
    fn has_break_between(&self, before: &[u8], after: &[u8]) -> bool {
        self.cfg.divide && breaks::is_border(&self.calls, before, after)
    }

    /// Whether `before` and `after`, written as one word, are divided right between them (SPEC §35, "Słowa sklejone"). A `=` ends a word.
    /// `is_over` = whether that word ends with `after`, `is_foreign` as in [`SecondReader::call_spaces`].
    fn divides(&self, before: &[u8], after: &[u8], is_over: bool, is_foreign: bool) -> bool {
        let is_over = is_over || after.contains(&breaks::BREAK);
        let (before, after) = (breaks::after_last(before), breaks::before_first(after));
        let is_border = |talk: glued::Talk| talk.is_border(before, after, is_over);
        self.cfg.divide
            && (glued::is_border(&self.calls, before, after)
                || self.call_spaces(is_foreign).is_some_and(is_border))
    }

    /// What a conversation knows about the spaces of a callsign (SPEC §35, "Odstępy przy znaku w rozmowie"); `None` = its rules are off, or it is none.
    /// `is_foreign` = it is in another language.
    fn call_spaces(&self, is_foreign: bool) -> Option<glued::Talk<'_>> {
        let cfg = &self.cfg;
        let is_on = cfg.call_spaces || cfg.general_calls;
        let talk = (self.talk.as_ref()).filter(|_| cfg.divide && cfg.by_hand && is_on)?;
        Some(glued::Talk {
            calls: &self.calls,
            words: &talk.words,
            is_foreign,
            call_spaces: cfg.call_spaces,
            general_calls: cfg.general_calls,
        })
    }

    /// What tells a wrong copy of a callsign from another word (SPEC §35, "Zła kopia znaku w rozmowie"); `None` = the rule is off, or it is no conversation.
    fn copies(&self) -> Option<copies::Copies<'_>> {
        let cfg = &self.cfg;
        let talk = (self.talk.as_ref()).filter(|_| cfg.given_copies && cfg.by_hand)?;
        Some(copies::Copies {
            calls: &self.calls,
            words: &talk.words,
        })
    }

    /// What puts a callsign together that a slow hand has cut (SPEC §35, "Znak rozcięty przez wolną stację"); `None` = the rule is off, or it is no conversation.
    fn slow_calls(&self) -> Option<slow::Slow<'_>> {
        let cfg = &self.cfg;
        let talk = (self.talk.as_ref()).filter(|_| cfg.slow_calls && cfg.by_hand)?;
        Some(slow::Slow {
            calls: &self.calls,
            words: &talk.words,
        })
    }

    /// Whether a callsign of the list lies in `before` and `after` together, or may: when `after` is not `whole`, it goes on
    /// ([`glued::has_call_across`]).
    fn has_call_across(&self, before: &[u8], after: &[u8], whole: bool) -> bool {
        glued::has_call_across(&self.calls, before, after, whole)
    }

    /// Which of the words on both sides of a silence are whole by themselves, and how long ([`glued::known_beside`]).
    fn known_beside(&self, before: &[u8], after: &[u8], whole: bool) -> [Option<usize>; 2] {
        glued::known_beside(&self.calls, before, after, whole)
    }

    /// Whether the number of a report stands behind a silence ([`glued::has_number_beside`]).
    fn has_number_beside(&self, before: &[u8], after: &[u8]) -> bool {
        glued::has_number_beside(before, after)
    }

    /// The text with the callsigns put right whose first sign lost its start; `None` = there is no such callsign.
    fn mend_starts(
        &self,
        net: &[f32],
        from: usize,
        text: &[u8],
        chances: Option<&Chances>,
        whole: [bool; 2],
        behind: bool,
    ) -> Option<Vec<u8>> {
        let mut chars = starts::timed(net, from, text)?;
        let language = self.language(chances);
        let odds = |token, t| match behind {
            true => starts::odds_behind(|s| net::odds_before(net, s, t), token),
            false => net::odds_before(net, token, t),
        };
        let calls = self.tree(chances);
        if !starts::mend(&language, calls, odds, "", &self.cfg, whole, &mut chars) {
            return None;
        }
        // the spaces at both ends belong to the text
        let spaces = |n: usize| std::iter::repeat_n(SPACE, n);
        let begin = text.iter().take_while(|t| **t == SPACE).count();
        let end = text.iter().rev().take_while(|t| **t == SPACE).count();
        let mut out: Vec<u8> = spaces(begin).collect();
        out.extend(tidy::row(&chars));
        out.extend(spaces(end));
        Some(out)
    }

    /// How much more likely one text (tokens) is than another one (nats), by all that the reader knows about texts.
    fn likelier(&self, one: &[u8], other: &[u8], chances: Option<&Chances>) -> f64 {
        let language = self.language(chances);
        f64::from(language.text(one) - language.text(other))
    }

    /// All passes for the speeds from `slowest` (WPM) on, and what the coarse one found. They end with that one when its score is below
    /// `least`, and when it is a machine although only a text by hand is asked for.
    fn passes(&self, clip: &Work, slowest: f64, by_hand: bool, least: f64) -> (Found, Coarse) {
        let cfg = &self.cfg;
        // which speeds there are at all, and where the marks are
        let wpms = speeds(slowest, cfg.wpm_hi, COARSE_STEP);
        let lengths = [durations(
            &wpms,
            &self.classes[ANYBODY],
            cfg.coarse_step,
            cfg,
        )];
        let ev = clip.evidence(&[], cfg.coarse_step, &lengths, cfg);
        let key = Keying::new(&ev, &wpms, &lengths[0], cfg.tempo_cost, cfg);
        let forward = key.forward(cfg.dead);
        let score = f64::from(forward.total);
        let nothing = || {
            (
                Found::default(),
                Coarse {
                    fastest: 0.0,
                    score,
                },
            )
        };
        if score < least {
            return nothing();
        }
        let coarse = key.path(&forward);
        if coarse.marks.is_empty() {
            return nothing();
        }
        let mut best: Option<Found> = None;
        let operators = self.operators(clip, &coarse);
        if by_hand && operators.iter().all(|x| x.0 == MACHINE) {
            return nothing();
        }
        for (k, elements) in operators {
            if best.is_some() && clip.is_enough(cfg) {
                break;
            }
            let found = self.last(clip, k, &elements);
            if best.as_ref().is_none_or(|b| found.score > b.score) {
                best = Some(found);
            }
        }
        let fastest = coarse.fastest;
        (best.unwrap_or_default(), Coarse { fastest, score })
    }

    /// The speeds around those of a path with the relative step `step`, that of the path (`at`) among them, and the step of the
    /// lattice for them (samples).
    fn grid(&self, e: &Elements, step: f64, at: f64) -> (Vec<f64>, usize) {
        let wpms = speeds_at(e.slowest * SLOWER, e.fastest * FASTER, step, at);
        let fastest = wpms.last().copied().unwrap_or(self.cfg.wpm_hi);
        (wpms, lattice(fastest, self.cfg.dot_steps))
    }

    /// Cost of a step of the speed between two characters (nats): a machine does not change its speed.
    fn tempo(&self, class: usize, step: f64) -> f64 {
        let times = if class == MACHINE { 2.0 } else { 1.0 };
        times * self.cfg.tempo_cost * step / TEMPO_CHANGE
    }

    /// The hand of an operator of a class whose best path has the elements `e`.
    fn hand(&self, class: usize, e: &Elements) -> Fist {
        if class == MACHINE {
            self.classes[class].clone()
        } else {
            self.classes[class].adapted(e)
        }
    }

    /// The operator classes that get a final pass, the likeliest one first, and the elements of the best path of each.
    /// `coarse` = those of the coarse pass.
    fn operators(&self, clip: &Work, coarse: &Elements) -> Vec<(usize, Elements)> {
        let cfg = &self.cfg;
        let classes = || (0..self.classes.len()).filter(|k| *k != ANYBODY);
        let (wpms, h) = self.grid(coarse, cfg.class_step, coarse.speed);
        let lengths: Vec<_> = classes()
            .map(|k| durations(&wpms, &self.classes[k], h, cfg))
            .collect();
        let ev = clip.evidence(&coarse.marks, h, &lengths, cfg);
        let tempo = |k: usize| self.tempo(k, cfg.class_step);
        let mut all: Vec<(f64, usize, Elements)> = classes()
            .zip(&lengths)
            .map(|(k, lengths)| {
                let key = Keying::new(&ev, &wpms, lengths, tempo(k), cfg);
                let f = key.forward(cfg.dead);
                (f64::from(f.total), k, key.path(&f))
            })
            .collect();
        // a machine that leads clearly has won
        let hands = all.iter().filter(|x| x.1 != MACHINE).map(|x| x.0);
        let clear = hands.fold(f64::MIN, f64::max) + cfg.lead;
        if let Some(i) = all.iter().position(|x| x.1 == MACHINE && x.0 > clear) {
            let (_, k, e) = all.swap_remove(i);
            return vec![(k, e)];
        }
        // otherwise all paths together tell the classes apart, each operator with his own hand
        for (score, k, e) in &mut all {
            let lengths = durations(&wpms, &self.hand(*k, e), h, cfg);
            let sum = Keying::new(&ev, &wpms, &lengths, tempo(*k), cfg).sum();
            let cost = if *k == MACHINE { 0.0 } else { cfg.class_cost };
            *score = f64::from(sum) - cost;
        }
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        let least = all.first().map_or(0.0, |x| x.0) - cfg.close;
        // it is the operator of the part before: nobody else gets a pass
        let first = all.first().map(|x| x.1);
        let others = match clip.station.is_some_and(|s| Some(s.class) == first) {
            true => 0,
            false => clip.others,
        };
        all.into_iter()
            .enumerate()
            .take_while(|(i, x)| *i == 0 || *i <= others && x.0 > least)
            .map(|(_, (_, k, e))| (k, e))
            .collect()
    }

    /// The final pass with the hand of an operator of the class `k` whose best path without a text has the elements `e`.
    fn last(&self, clip: &Work, k: usize, e: &Elements) -> Found {
        let cfg = &self.cfg;
        let nothing = Found {
            class: k,
            ..Found::default()
        };
        let [first, others @ ..] = &cfg.channels[..] else {
            return nothing;
        };
        if e.marks.is_empty() {
            return nothing;
        }
        let at = if k == MACHINE { e.speed } else { e.usual };
        let (wpms, h) = self.grid(e, cfg.wpm_step, at);
        let lengths = [durations(&wpms, &self.hand(k, e), h, cfg)];
        let amp = clip.level.amplitude(&e.marks);
        let ev = Evidence::new(clip.b, clip.v, &amp, h, &lengths, cfg);
        let [lengths] = &lengths;
        let tempo = self.tempo(k, cfg.wpm_step);
        let key = Keying::new(&ev, &wpms, lengths, tempo, cfg);
        let pass = Coherent::new(
            &self.code,
            &clip.language,
            &clip.net,
            cfg,
            clip.b,
            clip.v,
            &amp,
            h,
        );
        let region = |edge: Vec<f32>, widest: f64| key.region(key.forward(cfg.dead + widest), edge);

        // the margins of every step; the stronger the signal, the less is a nat worth
        let mut edge = vec![cfg.edge as f32; ev.steps + 1];
        let mut ahead: Vec<f32> = ev
            .strength(&e.marks, (STRONG_S * FB) as usize / h)
            .iter()
            .map(|s| (f64::from(*s) / cfg.strong).max(1.0).sqrt() as f32 * cfg.ahead as f32)
            .collect();
        let mut possible = region(edge.clone(), cfg.edge);
        let search = |channel: Channel, region: &keying::Region, ahead: &[f32]| {
            let ev = &ev;
            let path = pass.search(&wpms, lengths, tempo, channel, Room { region, ev, ahead });
            clip.weighed.set(clip.weighed.get() + path.weighed);
            path
        };
        let mut path = search(*first, &possible, &ahead);
        // where it found nothing although something is there, it looks again with wider margins
        for round in 0..cfg.rounds {
            let missed = missed(&path, &e.marks, &ev, cfg);
            if missed.is_empty() || clip.is_enough(cfg) {
                break;
            }
            let factor = if round == 0 { cfg.again } else { cfg.wider };
            let wide = (cfg.edge * cfg.wider) as f32;
            let mut more = false;
            for part in &missed {
                for x in &mut ahead[part.clone()] {
                    *x *= factor as f32;
                }
                if round > 0 {
                    let edge = &mut edge[part.clone()];
                    more |= edge.iter().any(|x| *x < wide);
                    edge.fill(wide);
                }
            }
            if more {
                possible = region(edge.clone(), cfg.edge * cfg.wider);
            }
            let other = search(*first, &possible, &ahead);
            if other.score > path.score {
                path = other;
            }
        }
        // another channel can only win when it explains this path about as well
        let least = pass.evidence(&path.strokes, *first) - cfg.other_channel;
        let near =
            |c: &&Channel| pass.evidence(&path.strokes, **c) >= least && !clip.is_enough(cfg);
        let more: Vec<Path> = others
            .iter()
            .filter(near)
            .map(|c| search(*c, &possible, &ahead))
            .collect();
        for other in more {
            if other.score > path.score {
                path = other;
            }
        }
        if path.chars.is_empty() {
            return nothing;
        }
        let cost = if k == MACHINE { 0.0 } else { cfg.fit_cost };
        Found {
            score: path.score - cost,
            chars: path.chars,
            class: k,
        }
    }
}

/// The stretches (steps) in which a path is silent although the best one without a text, with the given `marks`, finds something
/// there that could stand alone. On a strong signal all texts may follow a reading that turns out to be impossible later, when
/// the right ones have been dropped; then everything back to the last break is lost.
fn missed(path: &Path, marks: &[Mark], ev: &Evidence, cfg: &SecondConfig) -> Vec<Range<usize>> {
    // the silent parts of the path, each with the start of the character before it
    let mut silent = Vec::new();
    let (mut end, mut character) = (0, None);
    for s in &path.strokes {
        if s.place == Place::Transmission {
            silent.push((end, s.from, character));
        }
        if s.place != Place::Inside {
            character = Some(s.from);
        }
        end = s.to;
    }
    silent.push((end, ev.steps, character));
    let second = FB as usize / ev.h;
    let mut out: Vec<Range<usize>> = Vec::new();
    for (start, end, character) in silent {
        let (mut sum, mut first, mut last) = (0f32, usize::MAX, 0);
        for (from, to, e) in marks.iter().map(|m| ev.of(*m)) {
            // a mark too short for the speeds of this pass says nothing
            if from >= start && to <= end && e != NOTHING {
                // a mark costs something without a text, too
                sum += e - 3.0;
                (first, last) = (first.min(from), last.max(to));
            }
        }
        if first > last {
            continue;
        }
        let length = ((last - first) * ev.h) as f64 / FB;
        if f64::from(sum) >= cfg.alone(length) {
            // the right way on may have been dropped in the character before it
            let near = first < start + 2 * second;
            let first = character.filter(|c| near && *c < first).unwrap_or(first);
            let from = first.saturating_sub(second / 4);
            let to = (last + second).min(ev.steps) + 1;
            match out.last_mut() {
                Some(part) if from <= part.end => *part = part.start.min(from)..part.end.max(to),
                _ => out.push(from..to),
            }
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use cw_core::morse;
    use cw_core::token;
    use fist::DOT_S;
    use level::Mark;

    /// The key of a text with dots of `dot` samples and a margin of 500 samples, and its marks.
    pub fn keyed(text: &str, dot: usize) -> (Vec<bool>, Vec<Mark>) {
        keyed_by(text, dot, &[1.0], &[1.0])
    }

    /// The same by an operator whose marks and gaps are longer or shorter by these factors, one after the other.
    fn keyed_by(text: &str, dot: usize, marks: &[f64], gaps: &[f64]) -> (Vec<bool>, Vec<Mark>) {
        let (mut by_mark, mut by_gap) = (marks.iter().cycle(), gaps.iter().cycle());
        let (mut key, mut marks) = (vec![false; 500], Vec::new());
        let times = |n: usize, by: Option<&f64>| (by.unwrap() * (n * dot) as f64).round() as usize;
        for t in token::encode(text).unwrap() {
            let pattern = morse::pattern(t).unwrap_or("");
            for (i, c) in pattern.chars().enumerate() {
                let from = key.len();
                let mark = times(if c == '-' { 3 } else { 1 }, by_mark.next());
                key.resize(from + mark, true);
                marks.push((from, key.len()));
                let last = i + 1 == pattern.len();
                key.resize(
                    key.len() + times(if last { 3 } else { 1 }, by_gap.next()),
                    false,
                );
            }
            if t == token::SPACE {
                key.resize(key.len() + 4 * dot, false);
            }
        }
        key.resize(key.len() + 500, false);
        (key, marks)
    }

    /// Sound of a text at 24 WPM, 600 Hz and the amplitude 0.1 in noise of the standard deviation `sigma`.
    pub fn audio(text: &str, sigma: f64) -> Vec<f32> {
        sound(&keyed(text, 25).0, sigma, 21)
    }

    /// The text keyed by a hand that keys badly, with about the same speed.
    pub fn keyed_by_hand(text: &str) -> (Vec<bool>, Vec<Mark>) {
        let marks = [1.0, 1.4, 0.7, 1.2, 0.8, 1.3, 0.9];
        let gaps = [1.3, 0.7, 1.5, 0.9, 1.2];
        keyed_by(text, 25, &marks, &gaps)
    }

    /// The sound of it.
    pub fn audio_by_hand(text: &str, sigma: f64) -> Vec<f32> {
        sound(&keyed_by_hand(text).0, sigma, 21)
    }

    /// The sound of a key in the noise with the number `seed`.
    pub fn sound(key: &[bool], sigma: f64, seed: u64) -> Vec<f32> {
        let n = key.len() * 16;
        let tone = cw_testkit::tone(600.0, 0.1, n);
        cw_testkit::noise(sigma, n, seed)
            .iter()
            .zip(tone)
            .enumerate()
            .map(|(i, (n, t))| n + if key[i / 16] { t } else { 0.0 })
            .collect()
    }

    pub fn reader(cfg: SecondConfig, calls: &[&str]) -> SecondReader {
        let table = Arc::new(CharTable::every_letter());
        SecondReader::new(cfg, table, Arc::new(CallTree::new(calls.iter().copied()))).unwrap()
    }

    #[test]
    fn the_same_callsigns_beside_the_list_give_the_same_tree() {
        let calls = ["K1ABC", "SP9XYG"];
        let r = reader(SecondConfig::default(), &calls);
        let words =
            |w: &[&str]| -> Vec<Vec<u8>> { w.iter().map(|w| token::encode(w).unwrap()).collect() };
        let first = r.beside(&words(&["SP9XYZ", "DL2XYZ"]));
        // in any order
        assert!(Arc::ptr_eq(
            &first,
            &r.beside(&words(&["DL2XYZ", "SP9XYZ"]))
        ));
        let other = r.beside(&words(&["SP9XYZ"]));
        assert!(!Arc::ptr_eq(&first, &other));
        // whether it was kept or is made again, the reading is the same
        let sound = audio("DE SP9XYZ K", 0.3);
        let read = |r: &SecondReader| {
            let tree = r.beside(&words(&["SP9XYZ"]));
            let chances = tree.chances(&r.calls, [], vec![3.0]);
            let clip = r.prepare(&sound, 600.0).unwrap();
            r.read(&clip, &[], "", Some(&chances)).unwrap()
        };
        let kept = read(&r);
        assert_eq!(kept, read(&r));
        assert_eq!(kept, read(&reader(SecondConfig::default(), &calls)));
    }

    fn read(r: &SecondReader, audio: &[f32]) -> Reading {
        r.read(&r.prepare(audio, 600.0).unwrap(), &[], "", None)
            .unwrap()
    }

    #[test]
    fn reads_machine_keying_in_noise() {
        let r = reader(SecondConfig::default(), &[]);
        for sigma in [0.05, 0.001] {
            let x = read(&r, &audio("CQ TEST K1ABC", sigma));
            assert_eq!(x.text, "CQ TEST K1ABC");
            assert_eq!(x.chars.len(), 11);
            assert!(x.score > 100.0 && x.class < 5);
            assert!(x.chars.iter().all(|c| (c.tone_hz - 600.0).abs() < 1.0));
            // the amplitude 0.1 is 0.05 in the channel
            assert!(x.chars.iter().all(|c| (c.level_db + 26.0).abs() < 2.0));
            assert!(x.chars.iter().all(|c| (c.wpm / 24.0 - 1.0).abs() < 0.1));
        }
    }

    #[test]
    fn the_tone_may_lie_beside_the_given_one() {
        let r = reader(SecondConfig::default(), &[]);
        let clip = r.prepare(&audio("CQ TEST K1ABC", 0.05), 591.3).unwrap();
        assert!((clip.offset_hz() - 8.7).abs() < 0.3);
        let x = r.read(&clip, &[], "", None).unwrap();
        assert_eq!(x.text, "CQ TEST K1ABC");
        assert!(x.chars.iter().all(|c| (c.tone_hz - 600.0).abs() < 0.5));
    }

    #[test]
    fn a_listed_callsign_scores_better_with_the_list() {
        let with = reader(SecondConfig::default(), &["K1ABC", "K1ABD", "DL2XYZ"]);
        let without = reader(SecondConfig::default(), &[]);
        // the second callsign is not in the list and is still read
        for (text, listed) in [("CQ TEST K1ABC", true), ("SP5QWE", false)] {
            let a = audio(text, 0.05);
            let (x, y) = (read(&with, &a), read(&without, &a));
            assert_eq!((x.text.as_str(), y.text.as_str()), (text, text));
            assert_eq!(x.score > y.score, listed);
        }
    }

    #[test]
    fn a_weight_decides_between_two_callsigns_that_sound_alike() {
        let list = |weights: [u32; 2]| {
            let calls = CallTree::with_weights(["K1ABH", "K1ABS"].into_iter().zip(weights));
            let table = Arc::new(CharTable::every_letter());
            SecondReader::new(SecondConfig::default(), table, Arc::new(calls)).unwrap()
        };
        // the largest and the smallest weight of the real list
        let [h, s, same] = [[4622, 20], [20, 4622], [7, 7]].map(list);
        let bare = reader(SecondConfig::default(), &["K1ABH", "K1ABS"]);
        // a sound in which the last letter is hard to tell
        let a = sound(&keyed("CQ TEST K1ABS", 25).0, 0.35, 0);
        assert_eq!(read(&h, &a).text, "CQ TEST K1ABH");
        assert_eq!(read(&s, &a).text, "CQ TEST K1ABS");
        // without weights, and with the same one for both, only the sound decides
        assert_eq!(read(&bare, &a).text, "CQ TEST K1ABS");
        assert_eq!(read(&same, &a).text, "CQ TEST K1ABS");
        // and a weight does not outvote a clear sound
        let clear = sound(&keyed("CQ TEST K1ABS", 25).0, 0.02, 0);
        assert_eq!(read(&h, &clear).text, "CQ TEST K1ABS");
    }

    #[test]
    fn a_reading_has_no_stray_letter_that_the_network_does_not_hear() {
        let (text, audio) = ("K1ABC E DL2XYZ", audio("K1ABC E DL2XYZ", 0.1));
        let (_, marks) = keyed(text, 25);
        let mut ends = marks.iter().map(|m| m.1 as f64 / 500.0);
        // the network writes every letter three dots after its end, but not the "E"
        let mut rows = vec![vec![-30.0f32; VOCAB]; audio.len() / 128];
        for r in &mut rows {
            r[usize::from(token::BLANK)] = -1e-6;
        }
        let mut heard = rows.clone();
        for t in token::encode(text).unwrap() {
            let n = morse::pattern(t).map_or(0, str::len);
            let Some(end) = ends.by_ref().take(n).last() else {
                continue;
            };
            for (rows, is_there) in [(&mut rows, t != 6), (&mut heard, true)] {
                if is_there {
                    let r = &mut rows[((end + 0.15 - 0.199) / 0.016).ceil() as usize];
                    (r[usize::from(token::BLANK)], r[usize::from(t)]) = (-3.0, -0.05);
                }
            }
        }
        let read = |stray: f64, rows: &[Vec<f32>]| {
            let cfg = SecondConfig {
                stray,
                ..SecondConfig::default()
            };
            let r = reader(cfg, &["K1ABC", "DL2XYZ"]);
            let clip = r.prepare(&audio, 600.0).unwrap();
            r.read(&clip, &rows.concat(), "", None).unwrap()
        };
        let off = read(0.0, &rows);
        assert_eq!(off.text, text);
        // the rule is off in the program
        assert_eq!(SecondConfig::default().stray, 0.0);
        assert_eq!(SecondConfig::talk().stray, 0.0);
        assert_eq!(read(60.0, &rows).text, "K1ABC DL2XYZ");
        assert_eq!(read(60.0, &heard).text, text);
        // in a conversation it stays when it is an ordinary word
        let read_talk = |word: &str, is_foreign: bool| {
            let table = Arc::new(cw_lang::CharTable::every_letter());
            let words = Arc::new(WordTree::new([word, "THE"], &table, 0.5));
            let cfg = SecondConfig {
                stray: 1e3,
                ..SecondConfig::talk()
            };
            let r = reader(cfg, &["K1ABC", "DL2XYZ"]).with_talk(Arc::clone(&table), words);
            assert!(r.learn_foreign(table).unwrap());
            let r = r.speaking(is_foreign);
            let clip = r.prepare(&audio, 600.0).unwrap();
            r.read(&clip, &rows.concat(), "", None).unwrap().text
        };
        let english = [read_talk("E", false), read_talk("A", false)];
        assert_eq!(english, [text, "K1ABC DL2XYZ"]);
        // and in another language always: nobody knows its words
        assert_eq!(read_talk("A", true), text);
    }

    #[test]
    fn a_reader_of_conversations_knows_where_their_words_end() {
        let mut model = cw_lang::NgramModel::new();
        for text in ["MY RIG IS HOMEMADE", "THE WX IS FINE"] {
            model.train(&token::encode(text).unwrap());
        }
        let table = CharTable::witten_bell(&model, 0.05).unwrap();
        let words = WordTree::new(["RIG", "WX"], &table, 0.5);
        let plain = || reader(SecondConfig::default(), &["K1ABC"]);
        let talk = plain().with_talk(Arc::new(table), Arc::new(words));
        // the gap after the "R" could be one between two words
        let mut gaps = [1.0; 14];
        gaps[8] = 1.9;
        let a = sound(&keyed_by("MY RIG", 25, &[1.0], &gaps).0, 0.02, 21);
        let [without, with] = [&plain(), &talk].map(|r| read(r, &a).text);
        assert_eq!([without.as_str(), with.as_str()], ["MY R IG", "MY RIG"]);
        // other traffic is read as well as before
        let x = read(&talk, &audio("CQ TEST K1ABC", 0.05));
        assert_eq!(x.text, "CQ TEST K1ABC");
    }

    #[test]
    fn only_a_text_by_hand_in_a_conversation_keeps_a_callsign_outside_the_list_whole() {
        let talk = |by_hand: bool| {
            let cfg = SecondConfig {
                by_hand,
                ..SecondConfig::default()
            };
            let words = WordTree::new(["DE"], &CharTable::every_letter(), 0.5);
            reader(cfg, &["DU7X"]).with_talk(Arc::new(CharTable::every_letter()), Arc::new(words))
        };
        let read = |r: &SecondReader, audio: &[f32]| {
            let clip = r.prepare(audio, 600.0).unwrap();
            r.read(&clip, &[], "DE DU7XCA", None).unwrap().text
        };
        let sent = "DE DU7X CA";
        let (machine, hand) = (audio(sent, 0.02), audio_by_hand(sent, 0.02));
        assert_eq!(read(&talk(true), &hand), "DE DU7XCA");
        for (by_hand, audio) in [(false, &hand), (true, &machine), (false, &machine)] {
            assert_eq!(read(&talk(by_hand), audio), sent);
        }
    }

    #[test]
    fn what_a_machine_has_sent_is_left_out_when_only_a_text_by_hand_is_asked_for() {
        let r = reader(SecondConfig::default(), &["K1ABC"]);
        let read = |audio: &[f32], by_hand: bool| {
            let clip = r.prepare(audio, 600.0).unwrap();
            r.read_part(&clip, &[], "", None, [true, by_hand], None)
                .unwrap()
        };
        let text = "CQ TEST K1ABC";
        let (machine, hand) = (audio(text, 0.02), audio_by_hand(text, 0.02));
        assert_eq!(read(&machine, false).text, text);
        assert_eq!(read(&machine, true), Reading::default());
        let x = read(&hand, true);
        assert!(x.text == text && x.class != MACHINE);
        assert_eq!(read(&hand, false), x);
    }

    #[test]
    fn a_second_look_at_a_slow_text_wins_only_with_a_better_score() {
        let a = audio("CQ TEST K1ABC", 0.05);
        // the text counts as slow, and a second look finds nothing better from 30 WPM on
        let cfg = SecondConfig {
            restarts_wpm: vec![30.0],
            ..SecondConfig::default()
        };
        assert_eq!(read(&reader(cfg, &[]), &a).text, "CQ TEST K1ABC");
    }

    #[test]
    fn behind_a_filter_only_the_likeliest_operator_gets_a_final_pass() {
        use super::receiver::tests::filtered;
        let flat = audio_by_hand("CQ TEST K1ABC", 0.05);
        let weighed = |audio: &[f32], others_behind: usize| {
            let cfg = SecondConfig {
                others_behind,
                // every operator is close enough
                close: 1e30,
                ..SecondConfig::default()
            };
            let x = read(&reader(cfg, &[]), audio);
            assert!(x.text.contains("K1ABC"), "{}", x.text);
            x.weighed
        };
        let behind = filtered(&flat, 475.0, 725.0);
        assert!(2 * weighed(&behind, 0) < weighed(&behind, 3));
        assert_eq!(weighed(&flat, 0), weighed(&flat, 3));
        // whose hand it is matters more in a conversation
        assert_eq!(SecondConfig::default().others_behind, 0);
        assert_eq!(SecondConfig::talk().others_behind, 3);
    }

    #[test]
    fn a_fast_text_that_was_read_as_slow_letters_is_found() {
        // 50 WPM in noise: a few slow letters explain it almost as well
        let a = sound(&keyed("CQ TEST K1ABC", 12).0, 0.27, 3);
        let read = |restarts_wpm: Vec<f64>| {
            let cfg = SecondConfig {
                restarts_wpm,
                ..SecondConfig::default()
            };
            read(&reader(cfg, &[]), &a)
        };
        let (once, again) = (read(Vec::new()), read(vec![18.0, 28.0]));
        assert!(!once.text.contains("K1ABC"), "{}", once.text);
        assert!(once.chars.iter().all(|c| c.wpm < 25.0));
        assert!(again.text.ends_with("K1ABC"), "{}", again.text);
        assert!(again.score > once.score + 10.0);
    }

    #[test]
    fn a_text_that_is_clearly_slow_is_not_looked_for_among_the_fast_ones() {
        let read = |sound: &[f32], restart_loss: f64| {
            let cfg = SecondConfig {
                restart_loss,
                ..SecondConfig::default()
            };
            read(&reader(cfg, &[]), sound)
        };
        // 50 WPM in noise, read as slow letters: without a text the fast marks are about as good as the slow ones
        let fast = sound(&keyed("CQ TEST K1ABC", 12).0, 0.27, 3);
        assert!(read(&fast, 8.0).text.ends_with("K1ABC"));
        assert_eq!(read(&fast, 8.0), read(&fast, 1e30));
        // 13 WPM: the same text with less work
        let slow = sound(&keyed("CQ TEST K1ABC", 46).0, 0.02, 21);
        let (once, again) = (read(&slow, 8.0), read(&slow, 1e30));
        assert_eq!(once.text, "CQ TEST K1ABC");
        assert_eq!((once.text, once.chars), (again.text, again.chars));
        assert!(once.weighed < again.weighed);
    }

    #[test]
    fn a_part_of_a_station_that_is_known_is_read_with_less_work() {
        let r = reader(SecondConfig::default(), &["K1ABC"]);
        let read = |audio: &[f32], station: Option<Station>| {
            let clip = r.prepare(audio, 600.0).unwrap();
            r.read_part(&clip, &[], "", None, [true, false], station)
                .unwrap()
        };
        // 13 WPM: it is not looked at from 18 WPM on when the part before was as slow
        let slow = sound(&keyed("CQ TEST K1ABC", 46).0, 0.02, 21);
        let once = read(&slow, None);
        let (wpm, class) = (speed(&once.chars).unwrap(), once.class);
        let again = read(&slow, Some(Station { wpm, class }));
        assert_eq!((&again.text, &again.chars), (&once.text, &once.chars));
        assert!(again.weighed < once.weighed);
        // a fast station that is read as a slow one is still found
        let fast = sound(&keyed("CQ TEST K1ABC", 12).0, 0.27, 3);
        for wpm in [48.0, 60.0] {
            let x = read(
                &fast,
                Some(Station {
                    wpm,
                    class: MACHINE,
                }),
            );
            assert!(x.text.ends_with("K1ABC"), "{}", x.text);
        }
    }

    #[test]
    fn the_speed_of_a_text_is_the_one_in_the_middle() {
        let r = reader(SecondConfig::default(), &[]);
        let mut chars = read(&r, &audio("TEST", 0.02)).chars;
        for (c, wpm) in chars.iter_mut().zip([20.0, 60.0, 22.0, 21.0]) {
            c.wpm = wpm;
        }
        assert_eq!(speed(&chars[..3]), Some(22.0));
        assert_eq!(speed(&chars), Some(22.0));
        assert_eq!(speed(&[]), None);
    }

    #[test]
    fn a_text_stays_when_another_one_is_not_looked_for() {
        // 13 WPM by hand, with a cost that makes the reading worth less than silence
        let key = keyed_by("CQ TEST K1ABC", 46, &[1.0, 1.2, 0.8], &[1.2, 0.8]).0;
        let cfg = SecondConfig {
            fit_cost: 1e5,
            restart_loss: 8.0,
            ..SecondConfig::default()
        };
        let x = read(&reader(cfg, &[]), &sound(&key, 0.1, 21));
        assert!(
            x.score < 0.0 && x.class != MACHINE,
            "{} {}",
            x.score,
            x.class
        );
        assert_eq!(x.text, "CQ TEST K1ABC");
    }

    #[test]
    fn too_much_work_makes_the_searches_narrower_and_fewer() {
        let a = audio("CQ TEST K1ABC", 0.05);
        // the marks weighed when so many are allowed, with a second look from 30 WPM on
        let weighed = |ahead: f64, marks: f64| {
            let cfg = SecondConfig {
                ahead,
                restarts_wpm: vec![30.0],
                marks_per_s: marks / (a.len() as f64 / 8000.0),
                ..SecondConfig::default()
            };
            let x = read(&reader(cfg, &[]), &a);
            assert_eq!(x.text, "CQ TEST K1ABC");
            x.weighed as f64
        };
        for ahead in [14.0, 60.0] {
            let all = weighed(ahead, 1e30);
            for marks in [all / 5.0, all / 10.0] {
                let some = weighed(ahead, marks);
                assert!(some > marks && some < 3.0 * marks, "{all} {marks} {some}");
            }
        }
    }

    #[test]
    fn the_network_and_the_first_text_have_a_say() {
        let r = reader(SecondConfig::default(), &["K1ABC"]);
        let clip = r.prepare(&audio("CQ TEST K1AB", 0.05), 600.0).unwrap();
        let alone = r.read(&clip, &[], "", None).unwrap();
        assert_eq!(alone.text, "CQ TEST K1AB");
        // the rows of a network that writes every character and space at its usual time, and those of one that is late
        let rows = |late: usize| -> Vec<f32> {
            let mut out = Vec::new();
            for (i, c) in alone.chars.iter().enumerate() {
                let next = alone.chars.get(i + 1);
                let usual = c.end_s + 3.07 * DOT_S / c.wpm;
                let word = next.is_none_or(|n| n.starts_word);
                let at = next.filter(|_| !word).map_or(usual, |n| n.start_s);
                let frame = ((at - 0.189) / 0.016).round() as usize + late;
                out.push((frame, token::token_str(c.token).unwrap()));
                if word {
                    out.push((frame + 6, " "));
                }
            }
            net::tests::network(700, &out, 0.999)
        };
        let score = |late| r.read(&clip, &rows(late), "", None).unwrap().score - alone.score;
        // up to 1.75 nats for each of the 10 characters
        assert!(score(0) > 10.0, "{}", score(0));
        assert!(score(40) < -5.0, "{}", score(40));
        // a callsign of the list that the program had already read stays
        let text = |first: &str| r.read(&clip, &rows(0), first, None).unwrap().text;
        assert_eq!(text("CQ TEST K1ABC"), "CQ TEST K1ABC");
        assert_eq!(text("CQ TEST K1AB"), "CQ TEST K1AB");
    }

    #[test]
    fn a_sign_of_an_error_with_a_longer_gap_is_the_one_that_the_network_hears() {
        let r = reader(SecondConfig::default(), &[]);
        // the gap between the fourth and the fifth of its eight dots is as long as one between two letters
        let mut gaps = [1.0; 24];
        gaps[10] = 2.8;
        let (key, marks) = keyed_by("HU<ERR> HUM", 25, &[1.0], &gaps);
        let clip = r.prepare(&sound(&key, 0.01, 21), 600.0).unwrap();
        // the signs come out three dots after their end; the eighth dot of the third one is mark 14
        let frame = |mark: usize| ((marks[mark].1 as f64 / FB + 0.15 - 0.189) / 0.016) as usize;
        let rows = |sign: &str| {
            let out = [(frame(3), "H"), (frame(6), "U"), (frame(14), sign)];
            net::tests::network(700, &out, 0.999)
        };
        let text = |rows: &[f32]| r.read(&clip, rows, "", None).unwrap().text;
        assert_eq!(text(&rows("<ERR>")), "HU<ERR> HUM");
        assert_eq!(text(&rows("H")), "HUHH HUM");
        assert_eq!(text(&[]), "HUHH HUM");
    }

    #[test]
    fn a_search_that_loses_a_part_of_a_strong_text_is_repeated() {
        // with so narrow a margin the right way through "TEST" is dropped
        let a = audio("CQ TEST K1ABC", 0.05);
        let text = |rounds: usize| {
            let cfg = SecondConfig {
                ahead: 2.0,
                strong: 1e30,
                rounds,
                ..SecondConfig::default()
            };
            read(&reader(cfg, &[]), &a).text
        };
        assert_eq!(
            (text(0).as_str(), text(3).as_str()),
            ("CQ K1ABC", "CQ TEST K1ABC")
        );
    }

    #[test]
    fn what_a_path_has_missed_is_found() {
        let cfg = SecondConfig::default();
        let (key, marks) = keyed("CQ K1ABC", 25);
        let b: Vec<Cx> = key
            .iter()
            .zip(signal::tests::noise(0.01, key.len(), 11))
            .map(|(k, n)| Cx {
                re: n.re + if *k { 0.03 } else { 0.0 },
                im: n.im,
            })
            .collect();
        let lengths = [durations(&[24.0], &classes()[ANYBODY], 2, &cfg)];
        let (v, amp) = (vec![2e-4; b.len()], vec![0.03; b.len()]);
        let ev = Evidence::new(&b, &v, &amp, 2, &lengths, &cfg);
        // "CQ" has eight marks, the "Q" begins with the fifth one
        let path = |known: Range<usize>| -> Path {
            let place = |i: usize| match i {
                _ if i == known.start => Place::Transmission,
                4 => Place::Character,
                _ => Place::Inside,
            };
            let stroke = |i: usize| coherent::Stroke {
                from: marks[i].0 / 2,
                to: marks[i].1 / 2,
                place: place(i),
            };
            Path {
                strokes: known.clone().map(stroke).collect(),
                ..Path::default()
            }
        };
        let look = |known| missed(&path(known), &marks, &ev, &cfg);
        let one = |known| match &look(known)[..] {
            [found] => found.clone(),
            more => panic!("{more:?}"),
        };
        assert!(look(0..marks.len()).is_empty());
        // nothing was found: from a quarter of a second before the first mark to a second after the last one
        let (first, last) = (marks[0].0 / 2, marks[marks.len() - 1].1 / 2);
        let end = (last + 250).min(ev.steps) + 1;
        assert_eq!(one(0..0), first - 62..end);
        // the second word is missing: the character before it is looked at again
        assert_eq!(one(0..8), marks[4].0 / 2 - 62..end);
        // the first word is missing
        assert_eq!(one(8..marks.len()), first - 62..marks[7].1 / 2 + 251);
        // all but one character: the two stretches overlap and are one
        assert_eq!(one(8..11), first - 62..end);
        // a mark that this pass does not know, shorter than its shortest one, does not count
        let mut more = marks.clone();
        more.insert(0, (marks[0].0 - 40, marks[0].0 - 36));
        assert_eq!(ev.of(more[0]).2, NOTHING);
        assert_eq!(missed(&path(0..0), &more, &ev, &cfg), look(0..0));
        // a faint mark cannot stand alone, a whole text of them can
        let faint = Evidence::new(&b, &vec![2e-3; b.len()], &amp, 2, &lengths, &cfg);
        assert!(missed(&path(0..0), &marks[..1], &faint, &cfg).is_empty());
        assert_eq!(missed(&path(0..0), &marks, &faint, &cfg), look(0..0));
    }

    #[test]
    fn sound_without_keying_gives_no_text() {
        let r = reader(SecondConfig::default(), &["K1ABC"]);
        assert_eq!(read(&r, &audio("", 0.05)).text, "");
        assert_eq!(read(&r, &vec![0.0; 24_000]).text, "");
        // a carrier for three spans of the search for carriers (125 frames of 16 ms, a new one every 62)
        let n = (125 + 2 * 62) * 128;
        let carrier = cw_testkit::tone(603.0, 0.3, n);
        let noise = cw_testkit::noise(0.01, n, 3);
        let both: Vec<f32> = carrier.iter().zip(&noise).map(|(x, y)| x + y).collect();
        assert_eq!(read(&r, &both).text, "");
    }

    #[test]
    fn the_length_of_a_clip_has_limits() {
        let r = reader(SecondConfig::default(), &[]);
        for n in [0, 1, 100, 3999] {
            assert_eq!(read(&r, &audio("E", 0.05)[..n]), Reading::default());
        }
        for n in [4000, 4001, 4015] {
            assert!(read(&r, &audio("E", 0.05)[..n]).chars.len() < 3);
        }
        let n = (SecondConfig::default().max_clip_s * 8000.0) as usize;
        assert!(r.prepare(&vec![0.0; n + 1], 600.0).is_err());
        for tone in [f64::NAN, -1.0, 5000.0] {
            assert!(r.prepare(&[0.0; 8000], tone).is_err());
        }
        // half a row of the network
        let clip = r.prepare(&[0.0; 8000], 600.0).unwrap();
        assert!(r.read(&clip, &[0.0; 60], "", None).is_err());
    }

    #[test]
    fn broken_and_overdriven_sound_does_no_harm() {
        let r = reader(SecondConfig::default(), &["K1ABC"]);
        let clean = audio("CQ TEST K1ABC", 0.05);
        let mut a = clean.clone();
        for (i, x) in a.iter_mut().enumerate() {
            match i % 4001 {
                0 => *x = f32::NAN,
                7 => *x = f32::INFINITY,
                11 => *x = f32::NEG_INFINITY,
                _ => {}
            }
        }
        assert_eq!(read(&r, &a).text, "CQ TEST K1ABC");
        assert_eq!(read(&r, &vec![f32::NAN; 16_000]).text, "");
        // clipped, and far beyond full scale
        let loud: Vec<f32> = clean.iter().map(|x| (40.0 * x).clamp(-1.0, 1.0)).collect();
        assert_eq!(read(&r, &loud).text, "CQ TEST K1ABC");
        let huge: Vec<f32> = clean.iter().map(|x| 1e30 * x).collect();
        read(&r, &huge);
        let square: Vec<f32> = (0..24_000)
            .map(|i| if i / 7 % 2 == 0 { 1.0 } else { -1.0 })
            .collect();
        read(&r, &square);
    }

    #[test]
    fn the_same_clip_gives_the_same_reading() {
        let r = reader(SecondConfig::default(), &["K1ABC"]);
        let a = audio("TEST SP5QWE", 0.12);
        let x = read(&r, &a);
        read(&r, &audio("CQ TEST K1ABC", 0.05));
        assert_eq!(read(&r, &a), x);
        let other = reader(SecondConfig::default(), &["K1ABC"]);
        assert_eq!(read(&other, &a), x);
    }

    #[test]
    fn a_callsign_and_a_report_that_are_sent_in_one_go_are_two_words() {
        let sound = audio("TEST K1ABC5NN", 0.05);
        // the search itself does not ask for callsigns: it would hear a space there
        let read_with = |divide: bool| {
            let cfg = SecondConfig {
                divide,
                p_list: 0.0,
                p_rep: 0.0,
                ..SecondConfig::default()
            };
            read(&reader(cfg, &["K1ABC"]), &sound)
        };
        let (one, two) = (read_with(false), read_with(true));
        assert_eq!(one.text, "TEST K1ABC5NN");
        assert_eq!(two.text, "TEST K1ABC 5NN");
        // nothing else is changed
        assert_eq!(one.chars.len(), two.chars.len());
        for (i, (a, b)) in one.chars.iter().zip(&two.chars).enumerate() {
            let starts_word = a.starts_word || i == 9;
            assert!(SecondChar { starts_word, ..*a } == *b, "{i}");
        }
    }

    #[test]
    fn a_network_that_is_sure_keeps_its_text() {
        assert!(is_sure(0.97) && is_sure(1.0));
        assert!(!is_sure(0.969) && !is_sure(0.0) && !is_sure(f64::NAN));
        let bad = SecondConfig {
            ahead: 0.0,
            ..SecondConfig::default()
        };
        let table = Arc::new(CharTable::every_letter());
        assert!(SecondReader::new(bad, table, Arc::default()).is_err());
    }
}
