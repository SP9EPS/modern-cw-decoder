//! The client of Hamlib `rigctld` (T40.1). The protocol is the default one of `rigctld(1)`: a command is one line (`f`, `m`, `t`, `F <Hz>`);
//! a `get` command answers its values one per line (`f`: the frequency in Hz; `m`: the mode token, then the passband in Hz; `t`: 0 for
//! receive, 1 to 3 for transmit); a command without values, and every failure, answers one line `RPRT <n>` (0 = done, negative = error).

use crate::error::RigError;
use crate::types::{RigClient, RigMode, RigState};
use crate::{CONNECT_TIMEOUT, FREQ_MAX_HZ, FREQ_MIN_HZ, IO_TIMEOUT, MAX_LINE};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};

/// Parses a frequency line (a decimal number of Hz); it must be finite and in range.
pub fn parse_freq(line: &str) -> Result<f64, RigError> {
    let t = line.trim();
    if t.is_empty() || t.len() > 32 {
        return Err(RigError::Protocol("frequency".into()));
    }
    if !t.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return Err(RigError::Protocol("frequency".into()));
    }
    let f: f64 = t
        .parse()
        .map_err(|_| RigError::Protocol("frequency".into()))?;
    if !f.is_finite() || !(FREQ_MIN_HZ..=FREQ_MAX_HZ).contains(&f) {
        return Err(RigError::OutOfRange);
    }
    Ok(f)
}

/// Parses a mode token (`CW`, `CWR`, `USB`, `LSB`, others are [`RigMode::Other`]); a token that is not letters and digits is an error.
pub fn parse_mode(line: &str) -> Result<RigMode, RigError> {
    let t = line.trim();
    if t.is_empty() || t.len() > 16 || !t.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(RigError::Protocol("mode".into()));
    }
    Ok(match t {
        "CW" => RigMode::Cw,
        "CWR" => RigMode::CwR,
        "USB" => RigMode::Usb,
        "LSB" => RigMode::Lsb,
        _ => RigMode::Other,
    })
}

/// Parses a passband line (an integer number of Hz, or -1); only checked, the value is not used.
pub fn parse_passband(line: &str) -> Result<i64, RigError> {
    let t = line.trim();
    if t.is_empty() || t.len() > 12 {
        return Err(RigError::Protocol("passband".into()));
    }
    t.parse::<i64>()
        .map_err(|_| RigError::Protocol("passband".into()))
}

/// Parses a PTT line: 0 is receive, 1 to 3 are transmit.
pub fn parse_ptt(line: &str) -> Result<bool, RigError> {
    match line.trim() {
        "0" => Ok(false),
        "1" | "2" | "3" => Ok(true),
        _ => Err(RigError::Protocol("ptt".into())),
    }
}

/// Parses an `RPRT <n>` line: `Ok(n)` for a well-formed one (0 = success), `Err` for anything else.
pub fn parse_rprt(line: &str) -> Result<i32, RigError> {
    let rest = line
        .trim()
        .strip_prefix("RPRT ")
        .ok_or_else(|| RigError::Protocol("not RPRT".into()))?;
    let n: i32 = rest
        .trim()
        .parse()
        .map_err(|_| RigError::Protocol("RPRT code".into()))?;
    Ok(n)
}

/// Whether a line is an error report (starts with `RPRT`).
fn is_rprt(line: &str) -> bool {
    line.trim_start().starts_with("RPRT")
}

/// The line that sets the frequency (Hz rounded to a whole number); the frequency must be in range.
pub fn set_freq_command(hz: f64) -> Result<String, RigError> {
    if !hz.is_finite() || !(FREQ_MIN_HZ..=FREQ_MAX_HZ).contains(&hz) {
        return Err(RigError::OutOfRange);
    }
    Ok(format!("F {}\n", hz.round() as u64))
}

/// A connection to a `rigctld`.
pub struct RigctldClient {
    addr: String,
    conn: Option<BufReader<TcpStream>>,
}

impl RigctldClient {
    /// A client for `addr` (`host:port`); the connection is opened by the first request and again after an error.
    pub fn new(addr: &str) -> Self {
        RigctldClient {
            addr: addr.to_string(),
            conn: None,
        }
    }

    fn connect(&mut self) -> Result<&mut BufReader<TcpStream>, RigError> {
        if self.conn.is_none() {
            let target = self
                .addr
                .to_socket_addrs()
                .map_err(|e| RigError::Io(e.to_string()))?
                .next()
                .ok_or_else(|| RigError::Io("no address".into()))?;
            let s = TcpStream::connect_timeout(&target, CONNECT_TIMEOUT)?;
            s.set_read_timeout(Some(IO_TIMEOUT))?;
            s.set_write_timeout(Some(IO_TIMEOUT))?;
            s.set_nodelay(true)?;
            self.conn = Some(BufReader::new(s));
        }
        self.conn
            .as_mut()
            .ok_or_else(|| RigError::Io("not connected".into()))
    }

    /// Sends a line and reads the answer lines with `lines` (the number of value lines expected when it is not an `RPRT` line).
    fn ask(&mut self, command: &str, values: usize) -> Result<Vec<String>, RigError> {
        let r = self.ask_inner(command, values);
        if r.is_err() {
            // the state of the stream is not known after an error: the next request opens a new connection
            self.conn = None;
        }
        r
    }

    fn ask_inner(&mut self, command: &str, values: usize) -> Result<Vec<String>, RigError> {
        let conn = self.connect()?;
        conn.get_mut().write_all(command.as_bytes())?;
        let mut out = Vec::new();
        let first = read_line(conn)?;
        if is_rprt(&first) {
            out.push(first);
            return Ok(out);
        }
        out.push(first);
        for _ in 1..values {
            out.push(read_line(conn)?);
        }
        Ok(out)
    }

    /// Reads the frequency.
    fn get_freq(&mut self) -> Result<f64, RigError> {
        let l = self.ask("f\n", 1)?;
        reject_rprt(&l)?;
        parse_freq(&l[0])
    }

    /// Reads the mode.
    fn get_mode(&mut self) -> Result<RigMode, RigError> {
        let l = self.ask("m\n", 2)?;
        reject_rprt(&l)?;
        parse_passband(&l[1])?;
        parse_mode(&l[0])
    }

    /// Reads the transmit state; a radio that does not say gives `None`.
    fn get_ptt(&mut self) -> Result<Option<bool>, RigError> {
        let l = self.ask("t\n", 1)?;
        if is_rprt(&l[0]) {
            // the radio or the backend does not know the state: not an error of the connection (a bad report still is)
            return parse_rprt(&l[0]).map(|_| None);
        }
        parse_ptt(&l[0]).map(Some)
    }
}

/// An `RPRT` answer to a `get` command is an error (code 0 included: a value was expected).
fn reject_rprt(lines: &[String]) -> Result<(), RigError> {
    if let Some(first) = lines.first() {
        if is_rprt(first) {
            return match parse_rprt(first)? {
                0 => Err(RigError::Protocol("no value".into())),
                n => Err(RigError::Rig(n)),
            };
        }
    }
    Ok(())
}

/// Reads one line of at most [`MAX_LINE`] bytes (without its end); a longer, unfinished or non-UTF-8 line is an error.
fn read_line<R: BufRead>(r: &mut R) -> Result<String, RigError> {
    let mut buf = Vec::new();
    let n = r
        .by_ref()
        .take(MAX_LINE as u64 + 1)
        .read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Err(RigError::Io("closed".into()));
    }
    if buf.last() != Some(&b'\n') {
        return Err(RigError::Protocol(if buf.len() > MAX_LINE {
            "line too long".into()
        } else {
            "line not finished".into()
        }));
    }
    buf.pop();
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    String::from_utf8(buf).map_err(|_| RigError::Protocol("not text".into()))
}

impl RigClient for RigctldClient {
    fn poll(&mut self) -> Result<RigState, RigError> {
        let freq_hz = self.get_freq()?;
        let mode = self.get_mode()?;
        let ptt = self.get_ptt()?;
        Ok(RigState { freq_hz, mode, ptt })
    }

    fn set_freq(&mut self, hz: f64) -> Result<(), RigError> {
        let cmd = set_freq_command(hz)?;
        let l = self.ask(&cmd, 1)?;
        match parse_rprt(&l[0])? {
            0 => Ok(()),
            n => Err(RigError::Rig(n)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequencies_are_numbers_in_range() {
        assert!((parse_freq("14250000\n").unwrap() - 14_250_000.0).abs() < 1e-9);
        assert!((parse_freq(" 7030000.5 ").unwrap() - 7_030_000.5).abs() < 1e-9);
        for bad in [
            "",
            "abc",
            "1e7",
            "-7030000",
            "NaN",
            "inf",
            "7030000 7040000",
            "99999999999999999999999999999999999",
        ] {
            assert!(parse_freq(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_freq("1000"), Err(RigError::OutOfRange));
        assert_eq!(parse_freq("900000000"), Err(RigError::OutOfRange));
    }

    #[test]
    fn modes_ptt_passbands_and_reports_are_parsed() {
        assert_eq!(parse_mode("CW").unwrap(), RigMode::Cw);
        assert_eq!(parse_mode("CWR\r").unwrap(), RigMode::CwR);
        assert_eq!(parse_mode("USB").unwrap(), RigMode::Usb);
        assert_eq!(parse_mode("LSB").unwrap(), RigMode::Lsb);
        assert_eq!(parse_mode("PKTUSB").unwrap(), RigMode::Other);
        for bad in ["", "C W", "CW;rm", "AAAAAAAAAAAAAAAAAAAA"] {
            assert!(parse_mode(bad).is_err(), "{bad}");
        }
        assert!(!parse_ptt("0").unwrap());
        assert!(parse_ptt("1").unwrap());
        assert!(parse_ptt("3").unwrap());
        assert!(parse_ptt("4").is_err() && parse_ptt("").is_err());
        assert_eq!(parse_passband("500").unwrap(), 500);
        assert_eq!(parse_passband("-1").unwrap(), -1);
        assert!(parse_passband("x").is_err());
        assert_eq!(parse_rprt("RPRT 0").unwrap(), 0);
        assert_eq!(parse_rprt("RPRT -11\n").unwrap(), -11);
        for bad in ["", "RPRT", "RPRT x", "OK 0", "RPRT 99999999999"] {
            assert!(parse_rprt(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_set_command_is_a_whole_number_of_hz_in_range() {
        assert_eq!(set_freq_command(7_030_000.4).unwrap(), "F 7030000\n");
        assert_eq!(set_freq_command(7_030_000.6).unwrap(), "F 7030001\n");
        assert_eq!(set_freq_command(10.0), Err(RigError::OutOfRange));
        assert_eq!(set_freq_command(f64::NAN), Err(RigError::OutOfRange));
        assert_eq!(set_freq_command(1e12), Err(RigError::OutOfRange));
    }

    #[test]
    fn a_line_is_limited_and_must_be_finished_text() {
        let mut ok = std::io::Cursor::new(b"hello\r\nrest".to_vec());
        assert_eq!(read_line(&mut ok).unwrap(), "hello");
        let mut unfinished = std::io::Cursor::new(b"no end".to_vec());
        assert!(read_line(&mut unfinished).is_err());
        let mut empty = std::io::Cursor::new(Vec::new());
        assert!(read_line(&mut empty).is_err());
        let mut long = std::io::Cursor::new(vec![b'a'; MAX_LINE + 10]);
        assert!(read_line(&mut long).is_err());
        let mut exact = vec![b'a'; MAX_LINE];
        exact.push(b'\n');
        assert_eq!(
            read_line(&mut std::io::Cursor::new(exact)).unwrap().len(),
            MAX_LINE
        );
        let mut bad = std::io::Cursor::new(vec![0xff, 0xfe, b'\n']);
        assert!(read_line(&mut bad).is_err());
    }

    #[test]
    fn a_get_answered_by_rprt_is_an_error_and_zero_is_not_a_value() {
        assert_eq!(reject_rprt(&["RPRT -1".into()]), Err(RigError::Rig(-1)));
        assert!(matches!(
            reject_rprt(&["RPRT 0".into()]),
            Err(RigError::Protocol(_))
        ));
        assert!(reject_rprt(&["7030000".into()]).is_ok());
        assert!(matches!(
            reject_rprt(&["RPRT zz".into()]),
            Err(RigError::Protocol(_))
        ));
    }
}
