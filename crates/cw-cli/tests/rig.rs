#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T40.4: `cw-cli rig` against a stand-in `rigctld` (status, watch, set, the refusals).

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// A radio on `127.0.0.1`: frequency, `ptt` (0/1) and what the client set; it answers connections for a few seconds.
/// The address of the stand-in, what the client set, and the frequency the stand-in has now.
type Stand = (String, Arc<Mutex<Vec<String>>>, Arc<Mutex<u64>>);

fn radio(ptt: &'static str) -> Stand {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    let sets = Arc::new(Mutex::new(Vec::new()));
    let freq = Arc::new(Mutex::new(7_030_123u64));
    let (s2, f2) = (sets.clone(), freq.clone());
    l.set_nonblocking(true).unwrap();
    thread::spawn(move || {
        let end = Instant::now() + Duration::from_secs(8);
        while Instant::now() < end {
            let Ok((mut c, _)) = l.accept() else {
                thread::sleep(Duration::from_millis(5));
                continue;
            };
            c.set_nonblocking(false).unwrap();
            let mut r = BufReader::new(c.try_clone().unwrap());
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let cmd = line.trim_end();
                let reply = match cmd {
                    "f" => format!("{}\n", *f2.lock().unwrap()),
                    "m" => "CWR\n500\n".to_string(),
                    "t" => format!("{ptt}\n"),
                    c if c.starts_with("F ") => {
                        s2.lock().unwrap().push(c.to_string());
                        *f2.lock().unwrap() = c[2..].parse().unwrap();
                        "RPRT 0\n".to_string()
                    }
                    _ => "RPRT -1\n".to_string(),
                };
                if c.write_all(reply.as_bytes()).is_err() {
                    break;
                }
            }
        }
    });
    (addr, sets, freq)
}

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cw-cli"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn status_prints_the_state_in_one_line() {
    let (addr, _, _) = radio("0");
    let o = cli(&["rig", "status", "--rigctld", &addr]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout), "7030123 Hz CW-R rx\n");
}

#[test]
fn watch_prints_a_change_once_with_the_utc_time() {
    let (addr, _, _) = radio("0");
    let o = cli(&[
        "rig",
        "watch",
        "--rigctld",
        &addr,
        "--count",
        "3",
        "--interval-ms",
        "50",
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout);
    // three readings of the same state give one line
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.trim_end().ends_with("UTC 7030123 Hz CW-R rx"), "{out}");
    assert_eq!(out.as_bytes()[2], b':');
}

#[test]
fn set_sets_and_reads_back_while_receiving() {
    let (addr, sets, _) = radio("0");
    let o = cli(&["rig", "set", "7040000", "--rigctld", &addr]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout), "7040000 Hz CW-R rx\n");
    assert_eq!(*sets.lock().unwrap(), vec!["F 7040000".to_string()]);
}

#[test]
fn set_is_refused_while_transmitting_and_out_of_range() {
    let (addr, sets, _) = radio("1");
    let o = cli(&["rig", "set", "7040000", "--rigctld", &addr]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("transmitting"));
    assert!(sets.lock().unwrap().is_empty());
    let (addr2, sets2, _) = radio("0");
    let o = cli(&["rig", "set", "5", "--rigctld", &addr2]);
    assert!(!o.status.success());
    assert!(sets2.lock().unwrap().is_empty());
}

#[test]
fn a_dead_address_is_an_error_not_a_hang() {
    let free = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = free.local_addr().unwrap().to_string();
    drop(free);
    let t0 = Instant::now();
    let o = cli(&["rig", "status", "--rigctld", &a]);
    assert!(!o.status.success());
    assert!(t0.elapsed() < Duration::from_secs(5));
}

/// A stand-in `flrig` (HTTP/XML-RPC) that answers `n` requests.
fn flrig_radio(n: usize) -> String {
    use std::io::Read;
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    l.set_nonblocking(true).unwrap();
    thread::spawn(move || {
        let end = Instant::now() + Duration::from_secs(8);
        let mut done = 0;
        while done < n && Instant::now() < end {
            let Ok((mut c, _)) = l.accept() else {
                thread::sleep(Duration::from_millis(5));
                continue;
            };
            c.set_nonblocking(false).unwrap();
            c.set_read_timeout(Some(Duration::from_millis(300)))
                .unwrap();
            let mut buf = [0u8; 4096];
            let k = c.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..k]).to_string();
            let v = if req.contains("rig.get_vfo") {
                "<string>7030123</string>"
            } else if req.contains("rig.get_mode") {
                "<string>CW-R</string>"
            } else {
                "<int>0</int>"
            };
            let body = format!("<?xml version=\"1.0\"?><methodResponse><params><param><value>{v}</value></param></params></methodResponse>");
            let _ = c.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            );
            done += 1;
        }
    });
    addr
}

#[test]
fn status_reads_an_flrig_with_the_flag() {
    let addr = flrig_radio(3);
    let out = cli(&["rig", "status", "--flrig", &addr]);
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(
        out.status.success(),
        "{text} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("7030123"), "{text}");
}
