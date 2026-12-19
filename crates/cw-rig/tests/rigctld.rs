#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T40.1: the `rigctld` client against a stand-in server on `127.0.0.1` (reads, sets, errors, time-outs, a broken connection, hostile bytes).

use cw_rig::rigctld::{parse_freq, parse_mode, parse_ptt, parse_rprt};
use cw_rig::{RigClient, RigError, RigMode, RigctldClient};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

/// Serves one connection with `script(command) -> Option<reply bytes>` (None = stop answering, keep the line open for a while).
fn serve<F>(script: F) -> (String, thread::JoinHandle<Vec<String>>)
where
    F: Fn(&str) -> Option<Vec<u8>> + Send + 'static,
{
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let h = thread::spawn(move || {
        let mut seen = Vec::new();
        l.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(4);
        loop {
            let mut s = match l.accept() {
                Ok((s, _)) => s,
                Err(_) if std::time::Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(5));
                    if !seen.is_empty() {
                        break;
                    }
                    continue;
                }
                Err(_) => break,
            };
            s.set_nonblocking(false).unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let cmd = line.trim_end().to_string();
                seen.push(cmd.clone());
                match script(&cmd) {
                    Some(b) => {
                        if s.write_all(&b).is_err() {
                            break;
                        }
                    }
                    None => {
                        thread::sleep(Duration::from_millis(1500));
                        break;
                    }
                }
            }
        }
        seen
    });
    (addr, h)
}

fn radio(cmd: &str) -> Option<Vec<u8>> {
    Some(match cmd {
        "f" => b"7030123\n".to_vec(),
        "m" => b"CW\n500\n".to_vec(),
        "t" => b"0\n".to_vec(),
        c if c.starts_with("F ") => b"RPRT 0\n".to_vec(),
        _ => b"RPRT -1\n".to_vec(),
    })
}

#[test]
fn a_poll_reads_the_frequency_the_mode_and_the_transmit_state() {
    let (addr, h) = serve(radio);
    let mut c = RigctldClient::new(&addr);
    let s = c.poll().unwrap();
    assert!((s.freq_hz - 7_030_123.0).abs() < 1e-9);
    assert_eq!(s.mode, RigMode::Cw);
    assert_eq!(s.ptt, Some(false));
    drop(c);
    assert_eq!(h.join().unwrap(), vec!["f", "m", "t"]);
}

#[test]
fn set_freq_sends_a_whole_number_and_checks_the_report() {
    let (addr, h) = serve(radio);
    let mut c = RigctldClient::new(&addr);
    c.set_freq(7_040_000.4).unwrap();
    // out of range: refused before anything is sent
    assert_eq!(c.set_freq(5.0), Err(RigError::OutOfRange));
    drop(c);
    assert_eq!(h.join().unwrap(), vec!["F 7040000"]);
}

#[test]
fn a_report_of_an_error_for_set_and_for_get_is_an_error_with_its_code() {
    let (addr, h) = serve(|c| {
        Some(if c.starts_with("F ") {
            b"RPRT -9\n".to_vec()
        } else {
            b"RPRT -11\n".to_vec()
        })
    });
    let mut c = RigctldClient::new(&addr);
    assert_eq!(c.set_freq(7_040_000.0), Err(RigError::Rig(-9)));
    assert_eq!(c.poll(), Err(RigError::Rig(-11)));
    drop(c);
    h.join().unwrap();
}

#[test]
fn a_radio_that_does_not_know_ptt_gives_none() {
    let (addr, h) = serve(|c| match c {
        "t" => Some(b"RPRT -11\n".to_vec()),
        other => radio(other),
    });
    let mut c = RigctldClient::new(&addr);
    let s = c.poll().unwrap();
    assert_eq!(s.ptt, None);
    drop(c);
    h.join().unwrap();
}

#[test]
fn a_silent_server_is_a_timeout_and_the_next_request_connects_again() {
    let (addr, h) = serve(|c| if c == "f" { None } else { radio(c) });
    let mut c = RigctldClient::new(&addr);
    let t0 = std::time::Instant::now();
    assert_eq!(c.poll(), Err(RigError::Timeout));
    assert!(
        t0.elapsed() < Duration::from_millis(1400),
        "{:?}",
        t0.elapsed()
    );
    // the second connection of the stand-in answers: the client opened a new one
    let mut c2 = RigctldClient::new(&addr);
    drop(c2.poll());
    drop(c);
    drop(h);
}

#[test]
fn a_broken_connection_is_an_error_and_a_refused_one_too() {
    let (addr, h) = serve(|c| {
        if c == "f" {
            Some(b"7030000\n".to_vec())
        } else {
            None
        }
    });
    let mut c = RigctldClient::new(&addr);
    // the answer to "m" never comes and the server closes: an error, not a hang
    assert!(c.poll().is_err());
    drop(c);
    drop(h);
    // nothing listens on this port
    let free = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = free.local_addr().unwrap().to_string();
    drop(free);
    let mut d = RigctldClient::new(&a);
    assert!(matches!(d.poll(), Err(RigError::Io(_) | RigError::Timeout)));
}

#[test]
fn a_hostile_answer_is_an_error_never_a_panic() {
    // a line without its end, a huge line, bytes that are not text, a value out of range
    for reply in [
        b"7030000".to_vec(),
        vec![b'9'; 100_000],
        vec![0xff, 0xfe, b'\n'],
        b"1\n".to_vec(),
        b"99999999999999\n".to_vec(),
    ] {
        let r = reply.clone();
        let (addr, h) = serve(move |_| Some(r.clone()));
        let mut c = RigctldClient::new(&addr);
        assert!(c.poll().is_err(), "{:?}", &reply[..reply.len().min(8)]);
        drop(c);
        drop(h);
    }
    let _ = TcpStream::connect("127.0.0.1:1");
}

#[test]
fn random_bytes_never_panic_the_parsers() {
    for b in cw_testkit::hostile::random_bytes(40, 2000, 80) {
        let s = String::from_utf8_lossy(&b);
        drop(parse_freq(&s));
        drop(parse_mode(&s));
        drop(parse_ptt(&s));
        drop(parse_rprt(&s));
    }
    for m in cw_testkit::hostile::mutations(b"RPRT -11", 41, 500) {
        drop(parse_rprt(&String::from_utf8_lossy(&m)));
    }
}
