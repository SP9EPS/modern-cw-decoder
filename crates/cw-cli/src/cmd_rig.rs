//! `cw-cli rig status|watch|set`: reads the frequency, mode and PTT of a radio through Hamlib `rigctld` and sets the frequency (T40.4, M40).
//! The tool for a first try with the radio without the window program. `set` refuses while the radio transmits or when it does not say
//! whether it does, and checks the frequency afterwards.

use anyhow::{bail, Context, Result};
use clap::{Args, Subcommand};
use cw_rig::{FlrigClient, RigClient, RigMode, RigState, RigctldClient};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Arguments of `rig`.
#[derive(Args)]
pub struct RigArgs {
    #[command(subcommand)]
    pub action: RigAction,
}

/// Where the radio is.
#[derive(Args, Clone)]
pub struct Where {
    /// Address of Hamlib `rigctld` (`host:port`; the default port of `rigctld` is 4532). Keep it on this computer.
    #[arg(long, default_value = "127.0.0.1:4532")]
    pub rigctld: String,
    /// Address of `flrig` (`host:port`, XML-RPC; the default port is 12345) instead of `rigctld`. Keep it on this computer.
    #[arg(long)]
    pub flrig: Option<String>,
}

impl Where {
    /// The client for the radio chosen on the command line, and the words that name it in an error.
    pub(crate) fn client(&self) -> (Box<dyn RigClient + Send>, String) {
        match &self.flrig {
            Some(a) => (Box::new(FlrigClient::new(a)), format!("flrig at {a}")),
            None => (
                Box::new(RigctldClient::new(&self.rigctld)),
                format!("rigctld at {}", self.rigctld),
            ),
        }
    }
}

/// The actions of `rig`.
#[derive(Subcommand)]
pub enum RigAction {
    /// Print the frequency, mode and PTT once.
    Status(Where),
    /// Print the state each time the frequency, mode or PTT changes (with the UTC time).
    Watch {
        #[command(flatten)]
        at: Where,
        /// Milliseconds between two readings.
        #[arg(long, default_value_t = 250)]
        interval_ms: u64,
        /// Stop after this many readings (default: until stopped).
        #[arg(long)]
        count: Option<u64>,
    },
    /// Set the frequency of the VFO (Hz); refused while transmitting or when the PTT state is unknown.
    Set {
        /// The new frequency, Hz (100 kHz to 60 MHz).
        hz: f64,
        #[command(flatten)]
        at: Where,
    },
}

/// The mode as text.
fn mode_text(m: RigMode) -> &'static str {
    match m {
        RigMode::Cw => "CW",
        RigMode::CwR => "CW-R",
        RigMode::Usb => "USB",
        RigMode::Lsb => "LSB",
        RigMode::Other => "other",
    }
}

/// One line for a state: `<Hz> Hz <mode> <rx|tx|ptt?>`.
pub fn state_line(s: &RigState) -> String {
    let ptt = match s.ptt {
        Some(true) => "tx",
        Some(false) => "rx",
        None => "ptt?",
    };
    format!("{:.0} Hz {} {}", s.freq_hz, mode_text(s.mode), ptt)
}

/// Whether the radio may be set now: only when it says it is receiving.
pub fn may_set(s: &RigState) -> Result<(), &'static str> {
    match s.ptt {
        Some(false) => Ok(()),
        Some(true) => Err("the radio is transmitting"),
        None => Err("the radio does not say whether it is transmitting"),
    }
}

/// `HH:MM:SS` UTC of the moment.
fn utc_now() -> String {
    let s = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let day = s % 86_400;
    format!("{:02}:{:02}:{:02}", day / 3600, day % 3600 / 60, day % 60)
}

/// Runs the action.
pub fn run(args: &RigArgs) -> Result<()> {
    match &args.action {
        RigAction::Status(at) => {
            let (mut c, name) = at.client();
            let s = c.poll().with_context(|| name.clone())?;
            println!("{}", state_line(&s));
            Ok(())
        }
        RigAction::Watch {
            at,
            interval_ms,
            count,
        } => {
            let (mut c, _) = at.client();
            let mut last: Option<String> = None;
            let mut n = 0u64;
            loop {
                match c.poll() {
                    Ok(s) => {
                        let line = state_line(&s);
                        if last.as_deref() != Some(line.as_str()) {
                            println!("{} UTC {line}", utc_now());
                            last = Some(line);
                        }
                    }
                    Err(e) => {
                        let line = format!("error: {e}");
                        if last.as_deref() != Some(line.as_str()) {
                            println!("{} UTC {line}", utc_now());
                            last = Some(line);
                        }
                    }
                }
                n += 1;
                if count.is_some_and(|m| n >= m) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis((*interval_ms).max(50)));
            }
        }
        RigAction::Set { hz, at } => {
            let (mut c, name) = at.client();
            let before = c.poll().with_context(|| name.clone())?;
            if let Err(why) = may_set(&before) {
                bail!("not set: {why}");
            }
            c.set_freq(*hz).context("setting the frequency")?;
            let after = c.poll().context("reading the frequency back")?;
            println!("{}", state_line(&after));
            if (after.freq_hz - hz.round()).abs() > 1.0 {
                bail!(
                    "the radio shows {:.0} Hz, not the {:.0} Hz that was set",
                    after.freq_hz,
                    hz.round()
                );
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(ptt: Option<bool>) -> RigState {
        RigState {
            freq_hz: 7_030_123.0,
            mode: RigMode::CwR,
            ptt,
        }
    }

    #[test]
    fn a_state_is_one_line() {
        assert_eq!(state_line(&st(Some(false))), "7030123 Hz CW-R rx");
        assert_eq!(state_line(&st(Some(true))), "7030123 Hz CW-R tx");
        assert_eq!(state_line(&st(None)), "7030123 Hz CW-R ptt?");
    }

    #[test]
    fn the_radio_is_set_only_when_it_says_it_receives() {
        assert!(may_set(&st(Some(false))).is_ok());
        assert!(may_set(&st(Some(true))).is_err());
        assert!(may_set(&st(None)).is_err());
    }

    #[test]
    fn the_utc_clock_has_the_form_hh_mm_ss() {
        let t = utc_now();
        assert_eq!(t.len(), 8);
        assert!(t.as_bytes()[2] == b':' && t.as_bytes()[5] == b':');
    }
}
