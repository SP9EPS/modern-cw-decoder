#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! T40.2: the `flrig` client against a stand-in HTTP server on `127.0.0.1` (reads, set, fault, status other than 200, hostile bytes).

use cw_rig::{FlrigClient, RigClient, RigError, RigMode};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};

fn xml(v: &str) -> String {
    format!("<?xml version=\"1.0\"?><methodResponse><params><param><value>{v}</value></param></params></methodResponse>")
}

fn http(status: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/xml\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// Serves up to `n` connections, one request each: `script(request text) -> reply bytes`; returns the request texts.
fn serve<F>(n: usize, script: F) -> (String, thread::JoinHandle<Vec<String>>)
where
    F: Fn(&str) -> Vec<u8> + Send + 'static,
{
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    l.set_nonblocking(true).unwrap();
    let h = thread::spawn(move || {
        let mut seen = Vec::new();
        let end = Instant::now() + Duration::from_secs(4);
        while seen.len() < n && Instant::now() < end {
            let Ok((mut s, _)) = l.accept() else {
                thread::sleep(Duration::from_millis(5));
                continue;
            };
            s.set_nonblocking(false).unwrap();
            s.set_read_timeout(Some(Duration::from_millis(300)))
                .unwrap();
            let mut buf = vec![0u8; 8192];
            let mut got = 0;
            while let Ok(k) = s.read(&mut buf[got..]) {
                if k == 0 {
                    break;
                }
                got += k;
                let t = String::from_utf8_lossy(&buf[..got]).to_string();
                if let Some(i) = t.find("\r\n\r\n") {
                    let len = t
                        .lines()
                        .find_map(|l| l.strip_prefix("Content-Length: "))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if t.len() >= i + 4 + len {
                        break;
                    }
                }
            }
            let req = String::from_utf8_lossy(&buf[..got]).to_string();
            let _ = s.write_all(&script(&req));
            seen.push(req);
        }
        seen
    });
    (addr, h)
}

fn good(req: &str) -> Vec<u8> {
    if req.contains("rig.get_vfo") {
        http("200 OK", &xml("<string>7030100</string>"))
    } else if req.contains("rig.get_mode") {
        http("200 OK", &xml("<string>CW</string>"))
    } else if req.contains("rig.get_ptt") {
        http("200 OK", &xml("<int>0</int>"))
    } else {
        http("200 OK", &xml("<double>0</double>"))
    }
}

#[test]
fn poll_reads_frequency_mode_and_ptt() {
    let (addr, h) = serve(3, good);
    let st = FlrigClient::new(&addr).poll().unwrap();
    assert!((st.freq_hz - 7_030_100.0).abs() < 1e-9);
    assert_eq!(st.mode, RigMode::Cw);
    assert_eq!(st.ptt, Some(false));
    let seen = h.join().unwrap();
    assert_eq!(seen.len(), 3);
    assert!(seen[0].starts_with("POST /RPC2 HTTP/1.1"));
}

#[test]
fn set_freq_sends_a_double_in_hz() {
    let (addr, h) = serve(1, good);
    FlrigClient::new(&addr).set_freq(7_031_000.0).unwrap();
    let seen = h.join().unwrap();
    assert!(seen[0].contains("rig.set_frequency"));
    assert!(seen[0].contains("<double>7031000.000000</double>"));
}

#[test]
fn out_of_range_set_is_refused_before_any_connection() {
    let mut c = FlrigClient::new("127.0.0.1:1");
    assert_eq!(c.set_freq(10.0), Err(RigError::OutOfRange));
    assert_eq!(c.set_freq(f64::NAN), Err(RigError::OutOfRange));
}

#[test]
fn fault_and_http_errors_are_errors() {
    let fault = "<?xml version=\"1.0\"?><methodResponse><fault><value><struct><member><name>faultCode</name><value><int>-32601</int></value></member></struct></value></fault></methodResponse>";
    let (addr, _h) = serve(1, move |_| http("200 OK", fault));
    assert_eq!(FlrigClient::new(&addr).poll(), Err(RigError::Rig(-32601)));
    let (addr, _h) = serve(1, |_| http("500 Internal Server Error", "boom"));
    assert!(matches!(
        FlrigClient::new(&addr).poll(),
        Err(RigError::Protocol(_))
    ));
}

#[test]
fn hostile_answers_are_errors_not_panics() {
    let (addr, _h) = serve(1, |_| vec![b'x'; 40_000]);
    assert!(FlrigClient::new(&addr).poll().is_err());
    let (addr, _h) = serve(1, |_| http("200 OK", &xml("<string>99999999999</string>")));
    assert_eq!(FlrigClient::new(&addr).poll(), Err(RigError::OutOfRange));
    let (addr, _h) = serve(1, |_| b"\xff\xfe\r\n\r\n".to_vec());
    assert!(FlrigClient::new(&addr).poll().is_err());
}

#[test]
fn nothing_listening_is_an_io_error() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    drop(l);
    let got = FlrigClient::new(&addr).poll();
    // Windows retries a refused connection to a closed port until the time limit, so the same situation ends as a timeout there
    assert!(
        matches!(got, Err(RigError::Io(_)))
            || (cfg!(windows) && matches!(got, Err(RigError::Timeout))),
        "{got:?}"
    );
}
