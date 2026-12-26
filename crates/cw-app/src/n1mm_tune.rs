//! The one thing this program tells N1MM Logger+ (FUNC2.7): set the radio to a frequency. One datagram to a fixed address on this computer, sent
//! only by the thread of the link to the radio for an action of the operator ([`crate::rig`]). The listener (`n1mm.rs`) cannot send.

use cw_rig::{RigError, FREQ_MAX_HZ, FREQ_MIN_HZ};
use std::net::{Ipv4Addr, UdpSocket};

/// The port N1MM takes the command on (its manual, "Setting N1MM's Frequency from an External Program").
pub const TUNE_PORT: u16 = 13064;

/// The command. The name of the program is the one of the example in the manual: whether N1MM looks at it is not known (FUNC2.1, part 3b).
fn command(radio_nr: u8, hz: f64) -> Result<String, RigError> {
    // N1MM: the left button is radio 1, with two radios the right one is radio 2
    let button = match radio_nr {
        1 => "Left",
        2 => "Right",
        _ => return Err(RigError::Protocol("radio number".into())),
    };
    if !(FREQ_MIN_HZ..=FREQ_MAX_HZ).contains(&hz) {
        return Err(RigError::OutOfRange);
    }
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<radio_setfrequency>\r\n\t<app>WaterfallBandmap</app>\r\n\t<radionr>{radio_nr}</radionr>\r\n\
         \t<frequency>{:.2}</frequency>\r\n\t<mousebutton>{button}</mousebutton>\r\n</radio_setfrequency>\r\n",
        hz / 1000.0
    ))
}

/// Sends the command to `port` of this computer, once. N1MM does not answer: whether the radio moved is seen in its next packet.
pub fn send_frequency(port: u16, radio_nr: u8, hz: f64) -> Result<(), RigError> {
    let text = command(radio_nr, hz)?;
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    socket.send_to(text.as_bytes(), (Ipv4Addr::LOCALHOST, port))?;
    Ok(())
}

/// The port the command goes to.
#[cfg(not(test))]
pub fn port() -> u16 {
    TUNE_PORT
}

#[cfg(test)]
thread_local! {
    /// The port of the stand-in for N1MM: a test never reaches a real one.
    pub static TEST_PORT: std::cell::Cell<u16> = const { std::cell::Cell::new(0) };
}

/// The port the command goes to in a test.
#[cfg(test)]
pub fn port() -> u16 {
    TEST_PORT.with(std::cell::Cell::get)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_the_one_of_the_manual() {
        let c = command(1, 14_053_284.0).unwrap();
        let bare: String = c.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(
            bare,
            "<?xml version=\"1.0\" encoding=\"utf-8\"?> <radio_setfrequency> <app>WaterfallBandmap</app> <radionr>1</radionr> \
             <frequency>14053.28</frequency> <mousebutton>Left</mousebutton> </radio_setfrequency>"
        );
        let c = command(2, 7_000_000.0).unwrap();
        assert!(c.contains("<radionr>2<") && c.contains(">Right<") && c.contains(">7000.00<"));
        assert_eq!(TUNE_PORT, 13064);
    }

    #[test]
    fn another_radio_or_a_frequency_that_is_none_is_refused_and_nothing_is_sent() {
        let s = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_millis(100)))
            .unwrap();
        let port = s.local_addr().unwrap().port();
        for (nr, hz) in [
            (0, 7e6),
            (3, 7e6),
            (1, 0.0),
            (1, f64::NAN),
            (1, f64::INFINITY),
            (1, 1e12),
        ] {
            assert!(send_frequency(port, nr, hz).is_err(), "{nr} {hz}");
        }
        assert!(s.recv(&mut [0; 64]).is_err());
        send_frequency(port, 1, 7e6).unwrap();
        assert!(s.recv(&mut [0; 1024]).unwrap() > 100);
        assert!(s.recv(&mut [0; 64]).is_err(), "one datagram");
    }
}
