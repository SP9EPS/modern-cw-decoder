#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Several independent IQ streams (bands), one budget of decoders (FUNC1.2, SPEC §31), and from their events to stations and
//! spots (FUNC1.4a, SPEC §32).
//!
//! Every band is a [`cw_iq::live::LiveBand`] of its own, with its own sample rate, history and clock; a [`SkimSet`] queues what
//! the sources bring, advances the bands in steps of 0.1 s of their own streams and shares the decoders between them
//! ([`share_budget`]). All decoding is done by the [`cw_iq::bandpool`] threads shared with the skimmer of a whole band.
//! A [`Collector`] turns the events into readings of callsigns, a [`StationBook`] and spots; a [`ClockMap`] per band gives
//! their times. [`SkimFile`] reads the configuration file.
//!
//! The library never reads a clock, a file or a socket: a caller that works live passes the time to [`SkimSet::step_live`].

mod budget;
mod clock;
mod collect;
mod config;
mod error;
mod set;
mod settings;
mod stations;

pub use budget::share_budget;
pub use clock::{ClockMap, FALL_PER_S, RISE_PER_S, WINDOW_S};
pub use collect::{
    corrected_hz, skim_limits, Collector, CollectorBand, GapCount, SETTLE_S, SKIM_OPEN_SPOTS,
    SKIM_READINGS_PER_SPOT, SPOT_SPAN_S,
};
pub use config::{BandConfig, SkimSetConfig, DEFAULT_WORKERS, MAX_TRACKS};
pub use cw_iq::governor::{
    Governor, CALM_FOR_S, CALM_LAG_S, CUT_EVERY_S, CUT_PERCENT, FLOOR_TRACKS, LONGEST_CALM_S,
    OVERLOAD_LAG_S, RAISE_EVERY_S, RAISE_PARTS, TAKE_BACK_S,
};
pub use error::SkimError;
pub use set::{
    BandStatus, SetEvent, SetStatus, SkimSet, BLOCKS_PER_S, HITS_KEPT, LATE_AFTER_S, MAX_QUEUE_S,
    SILENT_AFTER_S,
};
pub use settings::{
    FileBand, SettingsError, SkimFile, DEFAULT_OUT_DIR, MAX_BANDS, MAX_PPM, MAX_SETTINGS_BYTES,
    MAX_WORKERS,
};
pub use stations::{
    Station, StationBook, StationState, CONFIRMED_READS, CQ_READS, MAX_STATIONS_PER_BAND,
    STATION_KEEP_S,
};
