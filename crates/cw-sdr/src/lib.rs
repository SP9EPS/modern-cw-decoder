//! Live IQ sources for the decoder (M44, T44.2): the [`IqDevice`] trait, two devices that need no hardware
//! ([`SimDevice`], [`FileDevice`]) and the receiver thread ([`Receiver`]) that owns a device, keeps a ring of frames
//! and reports gaps, retunes and link state as markers placed at exact frame positions.
//!
//! One channel of `radiod` comes over multicast RTP ([`rtp`], [`RadiodDevice`], helper `cw-sdr-radiod`, FUNC1.3).
//!
//! No native code and no `unsafe`: the SoapySDR adapter lives in the separate helper program (`cw-sdr-soapy`, T44.8).
//! Receive only: there is no transmit path in this crate.

pub mod band;
mod client;
pub mod decimate;
mod device;
mod error;
mod file;
pub mod proto;
mod radiod;
mod receiver;
pub mod record;
pub mod rtp;
pub mod rx;
mod server;
mod sim;
pub mod spec;

pub use client::{wait_for_ended_helpers, Remote, RemoteDevice, CHILD_GRACE, REPLY_WAIT};
pub use device::{Command, DeviceInfo, Frame, IqDevice, LateAnswer, Settings};
pub use error::{DeviceError, SdrError};
pub use file::FileDevice;
pub use radiod::{RadiodConfig, RadiodDevice, MAX_RATE, MIN_RATE, NO_CHANGES, QUEUE_SECONDS};
pub use receiver::{
    Backoff, CommandAnswer, Counters, CountersSnapshot, DeviceFactory, LinkState, Mark, MarkKind,
    Monitor, Piece, Receiver, ReceiverConfig, TIMEOUT_LIMIT,
};
pub use server::{serve, Host};
pub use sim::{morse_runs, SimDevice, SimFaults, SimScene, SimTone};
