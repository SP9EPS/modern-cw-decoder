//! Live IQ sources for the decoder (M44, T44.2): the [`IqDevice`] trait, two devices that need no hardware
//! ([`SimDevice`], [`FileDevice`]) and the receiver thread ([`Receiver`]) that owns a device, keeps a ring of frames
//! and reports gaps, retunes and link state as markers placed at exact frame positions.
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
mod receiver;
pub mod record;
pub mod rx;
mod server;
mod sim;
pub mod spec;

pub use client::{Remote, RemoteDevice};
pub use device::{Command, DeviceInfo, Frame, IqDevice, Settings};
pub use error::{DeviceError, SdrError};
pub use file::FileDevice;
pub use receiver::{
    Backoff, Counters, CountersSnapshot, DeviceFactory, LinkState, Mark, MarkKind, Monitor, Piece,
    Receiver, ReceiverConfig, TIMEOUT_LIMIT,
};
pub use server::{serve, Host};
pub use sim::{SimDevice, SimFaults, SimScene, SimTone};
