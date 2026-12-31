#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The spot server with a stand-in logger: a TCP client in the test.

use cw_spots::server::{ServerConfig, SpotServer, MAX_PUBLISH_LINE};
use cw_spots::{PROMPT, WELCOME};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const LINE: &str =
    "DX de SP0XXX-#:    7003.0  W1AW           CW   22 dB  25 WPM  CQ      1234Z\r\n";

fn cfg() -> ServerConfig {
    ServerConfig {
        port: 0,
        step: Duration::from_millis(5),
        spots_per_minute: 100_000,
        ..ServerConfig::default()
    }
}

fn connect(s: &SpotServer) -> TcpStream {
    let c = TcpStream::connect(("127.0.0.1", s.port())).unwrap();
    c.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    c
}

/// Everything the client receives until `pred` is true or `limit` passes.
fn read_until(c: &mut TcpStream, limit: Duration, pred: impl Fn(&[u8]) -> bool) -> Vec<u8> {
    let t0 = Instant::now();
    let mut got = Vec::new();
    let mut buf = [0u8; 4096];
    while t0.elapsed() < limit && !pred(&got) {
        match c.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => got.extend_from_slice(&buf[..n]),
            Err(_) => {}
        }
    }
    got
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

fn login(s: &SpotServer, call: &str) -> TcpStream {
    let mut c = connect(s);
    let got = read_until(&mut c, Duration::from_secs(2), |g| contains(g, PROMPT));
    assert!(contains(&got, PROMPT));
    c.write_all(format!("{call}\r\n").as_bytes()).unwrap();
    let got = read_until(&mut c, Duration::from_secs(2), |g| contains(g, "Welcome"));
    assert!(
        contains(&got, WELCOME.trim_end()),
        "{:?}",
        String::from_utf8_lossy(&got)
    );
    c
}

fn wait_for(limit: Duration, f: impl Fn() -> bool) -> bool {
    let t0 = Instant::now();
    while t0.elapsed() < limit {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    f()
}

#[test]
fn a_logger_logs_in_and_receives_the_spot_lines() {
    let s = SpotServer::start(cfg()).unwrap();
    let mut c = login(&s, "sp0xxx");
    assert!(wait_for(Duration::from_secs(2), || s.stats().logged_in == 1));
    assert!(s.publish(LINE));
    assert!(s.publish(LINE));
    let got = read_until(&mut c, Duration::from_secs(2), |g| {
        g.len() >= 2 * LINE.len()
    });
    assert_eq!(got, [LINE.as_bytes(), LINE.as_bytes()].concat());
    assert_eq!(s.stats().sent, 2);
}

#[test]
fn a_client_that_has_not_logged_in_gets_no_spots() {
    let s = SpotServer::start(cfg()).unwrap();
    let mut c = connect(&s);
    read_until(&mut c, Duration::from_secs(1), |g| contains(g, PROMPT));
    s.publish(LINE);
    let got = read_until(&mut c, Duration::from_millis(300), |g| contains(g, "DX de"));
    assert!(!contains(&got, "DX de"));
}

#[test]
fn the_fifth_client_is_told_and_closed_and_the_others_are_not_disturbed() {
    let s = SpotServer::start(cfg()).unwrap();
    let mut four: Vec<TcpStream> = (0..4).map(|_| login(&s, "W1AW")).collect();
    assert!(wait_for(Duration::from_secs(2), || s.stats().clients == 4));
    let mut fifth = connect(&s);
    let got = read_until(&mut fifth, Duration::from_secs(2), |g| {
        contains(g, "Too many")
    });
    assert!(contains(&got, "Too many connections"));
    assert!(wait_for(Duration::from_secs(2), || s.stats().rejected == 1));
    s.publish(LINE);
    for c in &mut four {
        let got = read_until(c, Duration::from_secs(2), |g| g.len() >= LINE.len());
        assert_eq!(got, LINE.as_bytes());
    }
    // a place frees up: a new client gets in
    drop(four.pop());
    assert!(wait_for(Duration::from_secs(2), || s.stats().clients == 3));
    login(&s, "K1ABC");
}

#[test]
fn the_sender_never_waits_for_a_client_that_does_not_read() {
    let s = SpotServer::start(ServerConfig {
        spots_per_minute: 10_000_000,
        ..cfg()
    })
    .unwrap();
    let _silent = login(&s, "W1AW"); // never reads again
    let t0 = Instant::now();
    for _ in 0..200_000 {
        s.publish(LINE);
    }
    // a full channel drops and counts instead of waiting: the loop is fast whatever the clients do
    assert!(t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
    let st = s.stats();
    assert!(st.dropped_queue > 0, "{st:?}");
    // the server still works for a new logger
    let mut c = login(&s, "K1ABC");
    assert!(wait_for(Duration::from_secs(5), || s.stats().logged_in >= 1));
    let _ = read_until(&mut c, Duration::from_millis(100), |_| false);
}

#[test]
fn a_burst_reaches_a_client_that_reads_whole_and_in_order() {
    let s = SpotServer::start(ServerConfig {
        port: 0,
        step: Duration::from_millis(5),
        ..ServerConfig::default()
    })
    .unwrap();
    let mut c = login(&s, "W1AW");
    assert!(wait_for(Duration::from_secs(2), || s.stats().logged_in == 1));
    let lines: Vec<String> = (0..300).map(|n| format!("DX de {n:03}\r\n")).collect();
    for l in &lines {
        assert!(s.publish(l));
    }
    let want = lines.concat();
    let got = read_until(&mut c, Duration::from_secs(5), |g| g.len() >= want.len());
    assert_eq!(String::from_utf8_lossy(&got), want);
    let st = s.stats();
    assert_eq!(
        (st.logged_in, st.dropped_slow, st.dropped_queue),
        (1, 0, 0),
        "{st:?}"
    );
}

#[test]
fn a_client_that_never_reads_is_disconnected_and_another_gets_its_lines_meanwhile() {
    let s = SpotServer::start(ServerConfig {
        spots_per_minute: 10_000_000,
        step: Duration::from_millis(1),
        ..cfg()
    })
    .unwrap();
    let _silent = login(&s, "W1AW"); // never reads again
    let mut reader = login(&s, "K1ABC");
    assert!(wait_for(Duration::from_secs(2), || s.stats().logged_in == 2));
    // long lines, so that the buffers of the system are full sooner
    let line = format!("DX de {}\r\n", "x".repeat(150));
    let t0 = Instant::now();
    let mut received = 0;
    let mut buf = [0u8; 65536];
    while t0.elapsed() < Duration::from_secs(60) && s.stats().dropped_slow == 0 {
        for _ in 0..16 {
            s.publish(&line);
        }
        if let Ok(n) = reader.read(&mut buf) {
            received += n;
        }
    }
    let st = s.stats();
    assert_eq!(st.dropped_slow, 1, "{st:?}");
    assert!(received > 0);
    // the reader is still there and gets what comes after
    assert!(wait_for(Duration::from_secs(2), || s.stats().logged_in == 1));
    assert!(s.publish(LINE));
    let got = read_until(&mut reader, Duration::from_secs(10), |g| {
        contains(g, "W1AW")
    });
    assert!(contains(&got, LINE));
}

#[test]
fn cluster_commands_are_ignored_and_never_echoed() {
    let s = SpotServer::start(cfg()).unwrap();
    let mut c = login(&s, "W1AW");
    c.write_all(b"sh/dx 10\r\nset/skimmer\r\nsh/wwv\r\nSECRETWORD\r\nbye\r\n")
        .unwrap();
    s.publish(LINE);
    let got = read_until(&mut c, Duration::from_secs(2), |g| g.len() >= LINE.len());
    assert_eq!(
        got,
        LINE.as_bytes(),
        "only the spot comes back, nothing of what the client said"
    );
    assert_eq!(s.stats().clients, 1, "`bye` does not close from our side");
}

#[test]
fn a_flood_of_lines_is_cut_off() {
    let s = SpotServer::start(cfg()).unwrap();
    let mut c = login(&s, "W1AW");
    c.write_all("x\r\n".repeat(60).as_bytes()).unwrap();
    assert!(wait_for(Duration::from_secs(3), || s
        .stats()
        .dropped_abusive
        == 1));
}

#[test]
fn a_flood_of_bytes_and_a_line_without_an_end_are_cut_off_without_memory_growth() {
    let s = SpotServer::start(cfg()).unwrap();
    let mut c = login(&s, "W1AW");
    let chunk = vec![b'A'; 1024];
    for _ in 0..8 {
        if c.write_all(&chunk).is_err() {
            break;
        }
    }
    assert!(wait_for(Duration::from_secs(3), || s
        .stats()
        .dropped_abusive
        == 1));
}

#[test]
fn bad_logins_close_the_connection_after_three() {
    let s = SpotServer::start(cfg()).unwrap();
    let mut c = connect(&s);
    read_until(&mut c, Duration::from_secs(1), |g| contains(g, PROMPT));
    c.write_all(b"\r\n\r\n\r\n").unwrap();
    assert!(wait_for(Duration::from_secs(3), || s
        .stats()
        .dropped_abusive
        == 1));
}

#[test]
fn random_bytes_from_a_client_never_hurt_the_server() {
    let s = SpotServer::start(cfg()).unwrap();
    for chunk in cw_testkit::hostile::random_bytes(7, 40, 600) {
        let mut c = connect(&s);
        let _ = c.write_all(&chunk);
        let _ = c.shutdown(std::net::Shutdown::Write);
    }
    // the server is still alive and serves a normal logger
    let mut c = login_retry(&s);
    s.publish(LINE);
    let got = read_until(&mut c, Duration::from_secs(2), |g| g.len() >= LINE.len());
    assert_eq!(got, LINE.as_bytes());
}

/// The hostile clients may still occupy the places for a moment: tries until a normal logger is let in.
fn login_retry(s: &SpotServer) -> TcpStream {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(10) {
        let mut c = connect(s);
        let got = read_until(&mut c, Duration::from_millis(300), |g| contains(g, PROMPT));
        if contains(&got, PROMPT) {
            c.write_all(b"W1AW\r\n").unwrap();
            let got = read_until(&mut c, Duration::from_secs(2), |g| contains(g, "Welcome"));
            assert!(contains(&got, "Welcome"));
            return c;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("no place became free");
}

#[test]
fn lines_above_the_spots_per_minute_limit_wait_and_are_not_dropped() {
    let s = SpotServer::start(ServerConfig {
        spots_per_minute: 5,
        ..cfg()
    })
    .unwrap();
    let mut c = login(&s, "W1AW");
    for _ in 0..12 {
        s.publish(LINE);
        std::thread::sleep(Duration::from_millis(20));
    }
    let got = read_until(&mut c, Duration::from_secs(1), |g| {
        g.len() >= 12 * LINE.len()
    });
    assert_eq!(got.len(), 5 * LINE.len());
    let st = s.stats();
    assert_eq!((st.dropped_queue, st.clients), (0, 1), "{st:?}");
}

#[test]
fn lines_that_are_not_spot_lines_are_refused_by_publish() {
    let s = SpotServer::start(cfg()).unwrap();
    for bad in [
        "no end",
        "DX de X\n",
        "DX de \x1b[31m\r\n",
        "DX de ŁÓDŹ\r\n",
        "A\r\nB\r\n",
        &"x".repeat(MAX_PUBLISH_LINE + 1),
    ] {
        assert!(!s.publish(bad), "{bad:?}");
    }
    assert_eq!(s.stats().dropped_invalid, 6);
}

#[test]
fn a_busy_port_is_an_error_and_stopping_frees_the_port() {
    let a = SpotServer::start(cfg()).unwrap();
    let port = a.port();
    let err = SpotServer::start(ServerConfig { port, ..cfg() });
    assert!(err.is_err());
    assert!(err.err().unwrap().to_string().contains(&port.to_string()));
    let mut c = connect(&a);
    read_until(&mut c, Duration::from_secs(1), |g| contains(g, PROMPT));
    a.stop();
    // closed: the port can be bound again at once, and the old client sees the end
    let b = SpotServer::start(ServerConfig { port, ..cfg() }).unwrap();
    assert_eq!(b.port(), port);
    let got = read_until(&mut c, Duration::from_secs(2), |_| false);
    assert!(!contains(&got, "DX de"));
}

#[test]
fn an_idle_logged_in_client_gets_a_keepalive_line() {
    let s = SpotServer::start(ServerConfig {
        keepalive: Duration::from_millis(100),
        ..cfg()
    })
    .unwrap();
    let mut c = login(&s, "W1AW");
    let got = read_until(&mut c, Duration::from_secs(2), |g| g.len() >= 2);
    assert!(got.starts_with(b"\r\n"), "{got:?}");
}

#[test]
fn a_client_that_connects_and_never_logs_in_is_dropped_and_frees_its_place() {
    let s = SpotServer::start(ServerConfig {
        login_timeout: Duration::from_millis(200),
        ..cfg()
    })
    .unwrap();
    let mut idle = connect(&s);
    read_until(&mut idle, Duration::from_secs(1), |g| contains(g, PROMPT));
    assert!(wait_for(Duration::from_secs(3), || s.stats().dropped_slow == 1));
    assert!(wait_for(Duration::from_secs(1), || s.stats().clients == 0));
    // a client that logs in at once is not touched by the timeout
    let mut ok = login(&s, "W1AW");
    std::thread::sleep(Duration::from_millis(400));
    assert!(s.publish(LINE));
    let got = read_until(&mut ok, Duration::from_secs(2), |g| contains(g, "DX de"));
    assert!(contains(&got, "DX de"));
}
