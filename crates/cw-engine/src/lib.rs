#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Engine: audio -> detector -> channels -> decoders -> events.

pub mod annotation;
pub mod copy_guard;
mod cut_start;
pub mod engine;
pub mod envelope;
pub mod error;
pub mod eventlog;
pub mod file_source;
pub mod final_text;
pub mod foreign;
pub mod hole;
pub mod keyed;
pub mod lookback;
pub mod paragraph;
pub mod pileup;
pub mod qrn_guard;
pub mod recorder;
pub mod replay;
mod row_parts;
pub mod rtty_context;
pub mod run_filter;
pub mod segrec;
pub mod text_sink;
pub mod tnc_link;
pub mod utc;
pub mod waterfall;
/// WAV reading (`cw_dsp::wav` since T34.21, given here under its old name).
pub use cw_dsp::wav;
pub mod worker;
pub mod zoom;

pub use copy_guard::{CopyGuard, CopyGuardConfig, MutedChannel, Peer};
pub use cw_decode::context::{DEFAULT_BEAM, DEFAULT_N_BEST};
pub use cw_lang::zonecheck::ZoneWarning;
pub use cw_lang::{
    valid_call, CallCandidate, CallStatus, Catalogue, ContextProfile, ExchangeFormat,
};
pub use engine::{
    active_calls_apply, active_calls_wanted, check_search, check_words, effective_lm_path,
    load_book, load_context_parts, rolling_context, scorer_from_parts,
    scorer_from_parts_with_words, second_reader, ChannelInfo, ChannelRows, ContextConfig,
    DecoderKind, Engine, EngineConfig, EngineEvent, EngineParts, LmMode, Mode, SecondOpinion,
    ACTIVE_CALLS_FOR_MANY, MAX_BEAM, MAX_LENGTH_BONUS, MAX_WORD_BONUS, MAX_WORD_LETTER_BONUS,
    ROLLING_ABBREV_FILE, ROLLING_BEAM, ROLLING_CALL_BONUS, ROLLING_HORIZON_S, ROLLING_LENGTH_BONUS,
    ROLLING_LM_FILE, ROLLING_LM_WEIGHT, ROLLING_N_BEST, ROLLING_WORDS_FILE, ROLLING_WORD_BONUS,
    ROLLING_WORD_LETTER_BONUS, SECOND_LM_FILE, SECOND_WAIT_S,
};
pub use error::EngineError;
pub use eventlog::{
    channel_text, AnchorSchedule, EventLog, EventLogError, LogHeader, LogRecord, EVENTLOG_VERSION,
};
pub use file_source::{FileControl, FileSource};
pub use foreign::{learn_foreign, FOREIGN_LM_FILE};
pub use pileup::{PileupReader, PileupWord};
pub use qrn_guard::{
    QrnCond, QrnDecision, QrnFeature, QrnGuard, QrnGuardConfig, QrnMuted, QrnTrack,
};
pub use recorder::Recorder;
pub use rtty_context::{rtty_context, rtty_profile, RTTY_CALL_BONUS, RTTY_GAP_S, RTTY_LM_WEIGHT};
pub use segrec::{SegmentRecord, SegmentedRecorder};
pub use text_sink::{AsciiLineSink, TextSink, TncWriter};
pub use tnc_link::{TncLink, TncNotice, TncTiming};
pub use worker::{AudioSource, Command, StreamOffsets, Worker};
