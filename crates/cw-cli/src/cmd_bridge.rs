//! `cw-cli bridge`: the bridge between the web page and the radio (M40, T40.11c). The page cannot open a socket, so this small HTTP server on
//! `127.0.0.1` reads and sets the radio through `rigctld` or `flrig` (the clients of `cw-rig`). It has the API, the checks and the limits of
//! `tools/web/rig-bridge.mjs` (`docs/web.md`, "Most do radia"); `tests/bridge.rs` runs the contract test of that file against this program.
//!
//!   GET  /api/rig/state -> {freq_hz, mode, ptt}   GET /api/rig/key -> {key}   POST /api/rig/tune (header X-CW-Rig, body {"freq_hz": N})
//!
//! With `--spots-port` the bridge also serves spots to a logger (M41, T41.7a): `cw_spots::server` listens on that port of `127.0.0.1` and the page
//! posts the spots it published (`POST /api/spots`, header `X-CW-Spots` with a session key from `GET /api/spots/key`, `GET /api/spots/state`).
//! The bridge checks every field and formats the line itself (`format_spot`, its own clock for the UTC); it never takes a ready line of text.
//!
//! Only the operator's tune request sets the frequency: never while the radio transmits or does not say, within 0.1-60 MHz, read back after.
//! No page is served and nothing is listened on but `127.0.0.1`; a page from another origin is served only when it is on `--allow-origin`.

use crate::cmd_bridge_sdr::{parse_set, SdrPlace, SetFailure};
use crate::cmd_rig::{may_set, Where};
use anyhow::{bail, Context, Result};
use clap::Args;
use cw_rig::{RigClient, RigMode, FREQ_MAX_HZ, FREQ_MIN_HZ};
use cw_spots::server::{ServerConfig, SpotServer};
use cw_spots::{clean_call, clean_node, format_spot_unix, SpotLine};
use serde_json::{json, Value};
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a key for one tune is valid.
const KEY_TTL: Duration = Duration::from_secs(30);
/// Keys kept at once; the oldest goes first.
const MAX_KEYS: usize = 8;
/// Largest request head and body we read.
const MAX_HEAD: usize = 8192;
const MAX_BODY: usize = 256;
/// The body of `POST /api/spots`: at most this many bytes and [`MAX_SPOTS_PER_POST`] spots.
const MAX_SPOTS_BODY: usize = 2048;
const MAX_SPOTS_PER_POST: usize = 8;
/// How long a spots session key is valid (the page asks for a new one before it runs out), and how many are kept.
const SPOTS_KEY_TTL: Duration = Duration::from_secs(600);
const MAX_SPOTS_KEYS: usize = 4;
/// Connections served at the same time.
const MAX_CONNECTIONS: usize = 16;
/// How long a connection may take to send its request.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
/// The radio must show the new frequency within this time (checked every 100 ms), by this much.
const READ_BACK: Duration = Duration::from_secs(1);
const TOLERANCE_HZ: f64 = 1.0;

/// Arguments of `bridge`.
#[derive(Args)]
pub struct BridgeArgs {
    #[command(flatten)]
    pub at: Where,
    /// The port of the bridge on 127.0.0.1 (0: any free one; the line printed at the start names it).
    #[arg(long, default_value_t = 8765)]
    pub port: u16,
    /// A page origin (`https://page.example`) that may call the bridge from another origin; repeat for more. None: only the bridge's own origin.
    #[arg(long = "allow-origin")]
    pub allow_origin: Vec<String>,
    /// Serve spots to a logger: the TCP port of the telnet server on 127.0.0.1 (0: any free one). Needs `--spots-node`. Off by default.
    #[arg(long, requires = "spots_node")]
    pub spots_port: Option<u16>,
    /// The callsign the telnet server answers as (the node is `CALL-#`).
    #[arg(long)]
    pub spots_node: Option<String>,
    /// Serve a receiver to the page (M44): the page polls its audio and state and sets the dial. Off by default.
    #[arg(long)]
    pub sdr: bool,
    /// The receiver: `sim`, `file:PATH`, `helper` (the SDR helper that came with this program) or `helper:PROGRAM [ARGS]` (see `cw-cli sdr list`).
    #[arg(long, default_value = "sim", requires = "sdr")]
    pub sdr_device: String,
    /// The dial frequency the receiver starts on, Hz.
    #[arg(long, default_value_t = 7_030_000.0, requires = "sdr")]
    pub sdr_dial: f64,
    /// Frames per second of the receiver (`sim` and `helper`).
    #[arg(long, default_value_t = 96_000, requires = "sdr")]
    pub sdr_rate: u32,
    /// The gain of the receiver, dB (devices that have one).
    #[arg(long, requires = "sdr")]
    pub sdr_gain: Option<f32>,
    /// Requests per second the bridge answers (the tests raise it).
    #[arg(long, default_value_t = 60, hide = true)]
    pub rate_per_s: u32,
}

/// A parsed request: what the checks need.
#[derive(Debug, Default, Clone)]
pub struct Request {
    /// `GET`, `POST`, ...
    pub method: String,
    /// The path without the query.
    pub path: String,
    /// The query (after the `?`), without it.
    pub query: String,
    /// Headers, names in lower case.
    pub headers: Vec<(String, String)>,
    /// The body (empty for a request without one).
    pub body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// An answer: status, extra headers, JSON body (empty: no body).
#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    /// HTTP status.
    pub status: u16,
    /// Headers besides the fixed ones.
    pub headers: Vec<(String, String)>,
    /// The JSON text, or empty.
    pub body: String,
    /// Binary content (then `body` is empty and the type is `application/octet-stream`).
    pub raw: Option<Vec<u8>>,
}

fn reply(status: u16, body: Value) -> Response {
    Response {
        status,
        headers: Vec::new(),
        body: body.to_string(),
        raw: None,
    }
}

/// The number of the first sample of a body of `/api/sdr/audio` (0 for a body that is not one).
fn chunk_start(raw: &[u8]) -> u64 {
    raw.first_chunk::<8>().map_or(0, |b| u64::from_le_bytes(*b))
}

/// The number of the sample after the last one of a body of `/api/sdr/audio` (0 for a body that is not one).
fn chunk_end(raw: &[u8]) -> u64 {
    chunk_start(raw) + (raw.len().saturating_sub(16) / 2) as u64
}

/// The headers that tell the page the hour of a sample; a page of another origin may read it only when it is named.
fn clock_headers(clock: Option<String>) -> Vec<(String, String)> {
    clock.map_or_else(Vec::new, |c| {
        vec![
            ("X-CW-Clock".into(), c),
            ("Access-Control-Expose-Headers".into(), "X-CW-Clock".into()),
        ]
    })
}

/// [`clock_headers`] and, when sound is missing in the answer, the header that tells the page where (T44.43).
fn sound_headers(clock: Option<String>, holes: Option<String>) -> Vec<(String, String)> {
    let mut headers = clock_headers(clock);
    if let Some(h) = holes {
        let expose = "Access-Control-Expose-Headers";
        headers.retain(|h| h.0 != expose);
        headers.push(("X-CW-Holes".into(), h));
        headers.push((expose.into(), "X-CW-Clock, X-CW-Holes".into()));
    }
    headers
}

fn error(status: u16, why: &str) -> Response {
    reply(status, json!({ "error": why }))
}

struct Inner {
    keys: Vec<(String, Instant)>,
    spots_keys: Vec<(String, Instant)>,
    sdr_keys: Vec<(String, Instant)>,
    window_start: Instant,
    window_count: u32,
}

/// The bridge: the radio, the allowed origins, the keys and the rate window. Everything but the sockets, so the checks are tested without them.
pub struct Bridge {
    rig: Mutex<Box<dyn RigClient + Send>>,
    port: u16,
    allowed: Vec<String>,
    rate_per_s: u32,
    inner: Mutex<Inner>,
    spots: Option<Spots>,
    sdr: Option<SdrPlace>,
}

/// The spot server of the bridge and the node it answers as.
struct Spots {
    server: SpotServer,
    node: String,
}

/// 128 bits for a key from the operating system's randomness through `RandomState` (std draws its seeds from the OS): no dependency for it.
fn random_key() -> String {
    let mut out = String::new();
    for _ in 0..2 {
        let mut h = RandomState::new().build_hasher();
        h.write_u8(0);
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

/// The system clock as Unix seconds (the bridge is a program: it may read the clock; the UTC of a spot line is its time).
fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn mode_text(m: RigMode) -> &'static str {
    match m {
        RigMode::Cw => "CW",
        RigMode::CwR => "CW-R",
        RigMode::Usb => "USB",
        RigMode::Lsb => "LSB",
        RigMode::Other => "OTHER",
    }
}

impl Bridge {
    /// A bridge for the radio `rig`, answering on `port`, for the origins `allowed` (besides its own), at most `rate_per_s` requests a second.
    pub fn new(
        rig: Box<dyn RigClient + Send>,
        port: u16,
        allowed: Vec<String>,
        rate_per_s: u32,
    ) -> Self {
        Bridge {
            rig: Mutex::new(rig),
            port,
            allowed,
            rate_per_s,
            spots: None,
            sdr: None,
            inner: Mutex::new(Inner {
                keys: Vec::new(),
                spots_keys: Vec::new(),
                sdr_keys: Vec::new(),
                window_start: Instant::now(),
                window_count: 0,
            }),
        }
    }

    /// Adds the spot server `server` answering as `node` (`CALL`, without `-#`).
    pub fn with_spots(mut self, server: SpotServer, node: &str) -> Self {
        self.spots = Some(Spots {
            server,
            node: node.to_string(),
        });
        self
    }

    /// Adds the receiver the page polls (`/api/sdr/*`).
    pub fn with_sdr(mut self, sdr: SdrPlace) -> Self {
        self.sdr = Some(sdr);
        self
    }

    /// Whether the request has a key of `GET /api/sdr/key`. The key is kept (it serves every post until it runs out).
    fn sdr_key_ok(&self, req: &Request) -> bool {
        req.header("x-cw-sdr").is_some_and(|k| {
            self.inner
                .lock()
                .is_ok_and(|inner| inner.sdr_keys.iter().any(|(x, _)| x == k))
        })
    }

    /// `GET /api/spots/state`.
    fn spots_state(&self) -> Response {
        match &self.spots {
            None => reply(
                200,
                json!({"enabled": false, "port": 0, "clients": 0, "sent": 0, "dropped": 0}),
            ),
            Some(s) => {
                let st = s.server.stats();
                reply(
                    200,
                    json!({
                        "enabled": true,
                        "port": s.server.port(),
                        "clients": st.logged_in,
                        "sent": st.sent,
                        "dropped": st.dropped_rate + st.dropped_queue + st.dropped_invalid,
                    }),
                )
            }
        }
    }

    /// `POST /api/spots`: the fields of the spots are checked one by one and the whole post is refused when one is wrong; the bridge builds the
    /// lines itself, with its own clock for the UTC.
    fn post_spots(&self, body: &[u8], unix_s: f64) -> Response {
        let Some(sp) = &self.spots else {
            return error(404, "spots off");
        };
        let Ok(v) = serde_json::from_slice::<Value>(body) else {
            return error(400, "body");
        };
        let Some(list) = v.get("spots").and_then(Value::as_array) else {
            return error(400, "body");
        };
        if list.is_empty() || list.len() > MAX_SPOTS_PER_POST {
            return error(400, "count");
        }
        let mut lines = Vec::new();
        for item in list {
            let Some(call) = item
                .get("call")
                .and_then(Value::as_str)
                .and_then(clean_call)
            else {
                return error(400, "call");
            };
            let Some(hz) = item
                .get("freq_hz")
                .and_then(Value::as_f64)
                .filter(|h| h.is_finite() && (FREQ_MIN_HZ..=FREQ_MAX_HZ).contains(h))
            else {
                return error(400, "range");
            };
            // optional numbers: absent or null is "unknown"; anything else must be a finite number (clipped to what a line can show)
            let num = |k: &str, lo: f64, hi: f64| match item.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(x) => x
                    .as_f64()
                    .filter(|n| n.is_finite())
                    .map(|n| Some(n.clamp(lo, hi)))
                    .ok_or(()),
            };
            let (Ok(snr_db), Ok(wpm)) = (num("snr_db", -30.0, 99.0), num("wpm", 1.0, 99.0)) else {
                return error(400, "number");
            };
            let cq = match item.get("cq") {
                None | Some(Value::Null) => false,
                Some(Value::Bool(b)) => *b,
                Some(_) => return error(400, "cq"),
            };
            let line = SpotLine {
                call: call.to_string(),
                rf_hz: hz,
                snr_db,
                wpm,
                cq,
                rtty: false,
            };
            match format_spot_unix(&line, &sp.node, unix_s) {
                Some(l) => lines.push(l),
                None => return error(400, "call"),
            }
        }
        let accepted = lines.iter().filter(|l| sp.server.publish(l)).count();
        reply(
            200,
            json!({"accepted": accepted, "dropped": lines.len() - accepted}),
        )
    }

    fn state(&self) -> Result<cw_rig::RigState, Response> {
        let mut rig = self.rig.lock().map_err(|_| error(502, "radio"))?;
        rig.poll().map_err(|e| error(502, &e.to_string()))
    }

    fn tune(&self, hz: f64) -> Response {
        if !hz.is_finite() || !(FREQ_MIN_HZ..=FREQ_MAX_HZ).contains(&hz) {
            return error(400, "range");
        }
        let Ok(mut rig) = self.rig.lock() else {
            return error(502, "radio");
        };
        let before = match rig.poll() {
            Ok(s) => s,
            Err(e) => return error(502, &e.to_string()),
        };
        if may_set(&before).is_err() {
            return error(
                403,
                if before.ptt == Some(true) {
                    "transmitting"
                } else {
                    "ptt unknown"
                },
            );
        }
        if let Err(e) = rig.set_freq(hz) {
            return error(502, &e.to_string());
        }
        let end = Instant::now() + READ_BACK;
        loop {
            std::thread::sleep(Duration::from_millis(100));
            let st = match rig.poll() {
                Ok(s) => s,
                Err(e) => return error(502, &e.to_string()),
            };
            if (st.freq_hz - hz).abs() <= TOLERANCE_HZ {
                return reply(200, json!({ "freq_hz": st.freq_hz }));
            }
            if Instant::now() >= end {
                return error(502, &format!("read back {} Hz", st.freq_hz.round()));
            }
        }
    }

    /// Answers one request; `None` when the path is not the bridge's (a 404 for the caller).
    pub fn handle(&self, req: &Request) -> Option<Response> {
        if !req.path.starts_with("/api/rig/")
            && !req.path.starts_with("/api/spots")
            && !req.path.starts_with("/api/sdr/")
        {
            return None;
        }
        let origin = req.header("origin");
        let cors = origin.is_some_and(|o| self.allowed.iter().any(|a| a == o));
        let own = |o: &str| {
            o == format!("http://localhost:{}", self.port)
                || o == format!("http://127.0.0.1:{}", self.port)
        };
        let finish = |mut r: Response| {
            if cors {
                r.headers.push((
                    "Access-Control-Allow-Origin".into(),
                    origin.unwrap_or_default().into(),
                ));
                r.headers.push(("Vary".into(), "Origin".into()));
            }
            Some(r)
        };
        // DNS rebinding: the Host of a request to this server is its own address, nothing else
        let host = req.header("host").unwrap_or("");
        if host != format!("localhost:{}", self.port) && host != format!("127.0.0.1:{}", self.port)
        {
            return finish(error(403, "host"));
        }
        if origin.is_some_and(|o| !own(o)) && !cors {
            return finish(error(403, "origin"));
        }
        let site = req.header("sec-fetch-site");
        if site.is_some_and(|s| s != "same-origin" && s != "none") && !cors {
            return finish(error(403, "site"));
        }
        if req.method == "OPTIONS" {
            // the preflight of a listed origin (the custom header, the private network); everybody else got a 403 above
            if !cors {
                return finish(error(403, "origin"));
            }
            let mut r = Response {
                status: 204,
                headers: vec![
                    (
                        "Access-Control-Allow-Methods".into(),
                        "GET, POST, OPTIONS".into(),
                    ),
                    (
                        "Access-Control-Allow-Headers".into(),
                        "X-CW-Rig, X-CW-Spots, X-CW-Sdr, Content-Type".into(),
                    ),
                    ("Access-Control-Max-Age".into(), "60".into()),
                ],
                body: String::new(),
                raw: None,
            };
            if req.header("access-control-request-private-network") == Some("true") {
                r.headers
                    .push(("Access-Control-Allow-Private-Network".into(), "true".into()));
            }
            return finish(r);
        }
        let now = Instant::now();
        {
            let Ok(mut inner) = self.inner.lock() else {
                return finish(error(502, "internal"));
            };
            if now.duration_since(inner.window_start) >= Duration::from_secs(1) {
                inner.window_start = now;
                inner.window_count = 0;
            }
            inner.window_count += 1;
            if inner.window_count > self.rate_per_s {
                return finish(error(429, "rate"));
            }
            inner.keys.retain(|(_, t)| now.duration_since(*t) < KEY_TTL);
            inner
                .spots_keys
                .retain(|(_, t)| now.duration_since(*t) < SPOTS_KEY_TTL);
            inner
                .sdr_keys
                .retain(|(_, t)| now.duration_since(*t) < SPOTS_KEY_TTL);
        }
        let r = match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/api/rig/key") => {
                let key = random_key();
                if let Ok(mut inner) = self.inner.lock() {
                    inner.keys.push((key.clone(), now));
                    if inner.keys.len() > MAX_KEYS {
                        inner.keys.remove(0);
                    }
                }
                reply(200, json!({ "key": key }))
            }
            ("GET", "/api/rig/state") => match self.state() {
                Ok(s) => reply(
                    200,
                    json!({ "freq_hz": s.freq_hz, "mode": mode_text(s.mode), "ptt": s.ptt }),
                ),
                Err(e) => e,
            },
            ("POST", "/api/rig/tune") => {
                let used = req.header("x-cw-rig").is_some_and(|k| {
                    self.inner.lock().is_ok_and(|mut inner| {
                        let before = inner.keys.len();
                        inner.keys.retain(|(x, _)| x != k);
                        inner.keys.len() < before
                    })
                });
                if !used {
                    error(403, "key")
                } else {
                    match serde_json::from_slice::<Value>(&req.body) {
                        Ok(v) => self.tune(v.get("freq_hz").and_then(Value::as_f64).unwrap_or(0.0)),
                        Err(_) => error(400, "body"),
                    }
                }
            }
            ("GET", "/api/spots/state") => self.spots_state(),
            ("GET", "/api/spots/key") => {
                if self.spots.is_none() {
                    error(404, "spots off")
                } else {
                    let key = random_key();
                    if let Ok(mut inner) = self.inner.lock() {
                        inner.spots_keys.push((key.clone(), now));
                        if inner.spots_keys.len() > MAX_SPOTS_KEYS {
                            inner.spots_keys.remove(0);
                        }
                    }
                    reply(200, json!({ "key": key }))
                }
            }
            ("POST", "/api/spots") => {
                // the session key is kept (it serves every post until it runs out), unlike the key of one tune
                let ok = req.header("x-cw-spots").is_some_and(|k| {
                    self.inner
                        .lock()
                        .is_ok_and(|inner| inner.spots_keys.iter().any(|(x, _)| x == k))
                });
                if !ok {
                    error(403, "key")
                } else {
                    self.post_spots(&req.body, unix_now())
                }
            }
            ("GET", "/api/sdr/state") => match &self.sdr {
                Some(s) => reply(200, s.state_json()),
                None => error(404, "sdr off"),
            },
            ("GET", "/api/sdr/audio") => match &self.sdr {
                Some(s) => {
                    let since = req
                        .query
                        .split('&')
                        .find_map(|kv| kv.strip_prefix("since="))
                        .and_then(|v| v.parse::<u64>().ok());
                    let raw = s.audio(since);
                    let (start, end) = (chunk_start(&raw), chunk_end(&raw));
                    Response {
                        status: 200,
                        headers: sound_headers(s.clock_before(end), s.holes_in(start, end)),
                        body: String::new(),
                        raw: Some(raw),
                    }
                }
                None => error(404, "sdr off"),
            },
            ("GET", "/api/sdr/key") => {
                if self.sdr.is_none() {
                    error(404, "sdr off")
                } else {
                    let key = random_key();
                    if let Ok(mut inner) = self.inner.lock() {
                        inner.sdr_keys.push((key.clone(), now));
                        if inner.sdr_keys.len() > MAX_SPOTS_KEYS {
                            inner.sdr_keys.remove(0);
                        }
                    }
                    reply(200, json!({ "key": key }))
                }
            }
            ("POST", "/api/sdr/open") => match (&self.sdr, self.sdr_key_ok(req)) {
                (None, _) => error(404, "sdr off"),
                (_, false) => error(403, "key"),
                // nothing can be chosen: the receiver is the one of the command line
                (Some(s), true) => reply(200, json!({ "opening": s.open_again() })),
            },
            ("POST", "/api/sdr/set") => match (&self.sdr, self.sdr_key_ok(req)) {
                (None, _) => error(404, "sdr off"),
                (_, false) => error(403, "key"),
                (Some(s), true) => match parse_set(&req.body) {
                    Ok(r) => match s.apply(&r) {
                        Ok(now) => reply(
                            200,
                            json!({ "ok": true, "gain_db": now.gain_db, "agc": now.agc }),
                        ),
                        Err(SetFailure::Refused(why)) => error(409, &why),
                        Err(SetFailure::NoAnswer) => error(504, "no answer"),
                    },
                    Err(why) => error(400, why),
                },
            },
            _ => error(405, "method"),
        };
        finish(r)
    }
}

/// Reads one request from the stream: the head up to the empty line, then a body of `Content-Length` bytes (at most [`MAX_BODY`]).
fn read_request(stream: &mut TcpStream) -> Result<Request, Response> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEAD {
            return Err(error(431, "head"));
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Err(error(400, "request")),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split(' ');
    let (method, target) = (
        parts.next().unwrap_or("").to_string(),
        parts.next().unwrap_or("").to_string(),
    );
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.clone(), String::new()),
    };
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let mut req = Request {
        method,
        path,
        query,
        headers,
        body: Vec::new(),
    };
    if req.header("transfer-encoding").is_some() {
        return Err(error(400, "body"));
    }
    let want: usize = match req.header("content-length") {
        None => 0,
        Some(v) => v.parse().map_err(|_| error(400, "body"))?,
    };
    let cap = if req.path == "/api/spots" {
        MAX_SPOTS_BODY
    } else {
        MAX_BODY
    };
    if want > cap {
        return Err(error(413, "body"));
    }
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < want {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Err(error(400, "body")),
            Ok(n) => body.extend_from_slice(&chunk[..n]),
        }
    }
    body.truncate(want);
    req.body = body;
    Ok(req)
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Bad Gateway",
    }
}

fn write_response(stream: &mut TcpStream, r: &Response) {
    let mut out = format!("HTTP/1.1 {} {}\r\n", r.status, reason(r.status));
    let kind = if r.raw.is_some() {
        "application/octet-stream"
    } else {
        "application/json"
    };
    out.push_str(&format!(
        "Content-Type: {kind}\r\nCache-Control: no-store\r\nConnection: close\r\n"
    ));
    for (k, v) in &r.headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    let len = r.raw.as_ref().map_or(r.body.len(), Vec::len);
    out.push_str(&format!("Content-Length: {len}\r\n\r\n"));
    let _ = stream.write_all(out.as_bytes());
    match &r.raw {
        Some(b) => {
            let _ = stream.write_all(b);
        }
        None => {
            let _ = stream.write_all(r.body.as_bytes());
        }
    }
}

/// Serves one connection: one request, one answer, close.
fn serve(mut stream: TcpStream, bridge: &Bridge) {
    let _ = stream.set_read_timeout(Some(REQUEST_TIMEOUT));
    let _ = stream.set_write_timeout(Some(REQUEST_TIMEOUT));
    let r = match read_request(&mut stream) {
        Ok(req) => bridge.handle(&req).unwrap_or_else(|| error(404, "path")),
        Err(r) => r,
    };
    write_response(&mut stream, &r);
    linger(&mut stream);
}

/// How much of a request the bridge reads and drops after its answer, and for how long, before it closes the connection.
const LINGER_BYTES: usize = 64 * 1024;
const LINGER_TIMEOUT: Duration = Duration::from_millis(250);

/// Closes the connection the way TCP wants it after an early answer (a 413 is sent before the body is read): ends the
/// sending side, then reads and drops what the client is still sending, bounded in bytes and time. Closing a socket with
/// unread input makes Windows (and others) reset the connection, and the client then loses the answer (`ECONNRESET`).
fn linger(stream: &mut TcpStream) {
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let _ = stream.set_read_timeout(Some(LINGER_TIMEOUT));
    let started = Instant::now();
    let mut left = LINGER_BYTES;
    let mut chunk = [0u8; 4096];
    while left > 0 && started.elapsed() < LINGER_TIMEOUT {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => left = left.saturating_sub(n),
        }
    }
}

/// Runs the bridge until the process is stopped.
pub fn run(args: &BridgeArgs) -> Result<()> {
    for o in &args.allow_origin {
        let host = o
            .strip_prefix("https://")
            .or_else(|| o.strip_prefix("http://"))
            .unwrap_or("");
        if host.is_empty() || host.contains('/') || host.contains(' ') {
            bail!("--allow-origin wants an origin such as https://page.example, got {o:?}");
        }
    }
    let listener =
        TcpListener::bind(("127.0.0.1", args.port)).context("opening the port on 127.0.0.1")?;
    let port = listener.local_addr()?.port();
    let (rig, name) = args.at.client();
    let mut bridge = Bridge::new(rig, port, args.allow_origin.clone(), args.rate_per_s);
    let mut spots_line = None;
    if let Some(sp) = args.spots_port {
        let node = args
            .spots_node
            .as_deref()
            .and_then(clean_node)
            .context("--spots-node wants a callsign such as SP0XXX")?;
        let server = SpotServer::start(ServerConfig {
            port: sp,
            ..ServerConfig::default()
        })
        .context("opening the spots port on 127.0.0.1")?;
        spots_line = Some(format!(
            "spots: node {node}-# listening on 127.0.0.1:{} (telnet; log in with any callsign)",
            server.port()
        ));
        bridge = bridge.with_spots(server, &node);
    }
    let mut sdr_line = None;
    if args.sdr {
        let sdr = SdrPlace::start(
            &args.sdr_device,
            args.sdr_dial,
            args.sdr_rate,
            args.sdr_gain,
            true,
        )
        .map_err(|e| anyhow::anyhow!(crate::cmd_bridge_sdr::start_fault(&e)))?;
        sdr_line = Some(if sdr.no_device() {
            "sdr: no receiver is seen. Is it plugged in? Start on the page tries again.".to_string()
        } else {
            format!(
                "sdr: {} on /api/sdr/ (audio of the dial frequency, state, settings)",
                args.sdr_device
            )
        });
        bridge = bridge.with_sdr(sdr);
    }
    let bridge = Arc::new(bridge);
    println!("rig bridge on http://127.0.0.1:{port}/api/rig/ (radio: {name}; Ctrl+C to stop)");
    if let Some(l) = spots_line {
        println!("{l}");
    }
    if let Some(l) = sdr_line {
        println!("{l}");
    }
    let _ = std::io::stdout().flush();
    let active = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming().flatten() {
        if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            active.fetch_sub(1, Ordering::SeqCst);
            let mut s = stream;
            write_response(&mut s, &error(503, "busy"));
            continue;
        }
        let (bridge, active) = (bridge.clone(), active.clone());
        std::thread::spawn(move || {
            serve(stream, &bridge);
            active.fetch_sub(1, Ordering::SeqCst);
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_rig::{RigError, RigState};

    struct Fake {
        state: RigState,
        follow: bool,
        sets: Vec<f64>,
    }
    struct Shared(Arc<Mutex<Fake>>);
    impl RigClient for Shared {
        fn poll(&mut self) -> Result<RigState, RigError> {
            Ok(self.0.lock().unwrap().state)
        }
        fn set_freq(&mut self, hz: f64) -> Result<(), RigError> {
            let mut f = self.0.lock().unwrap();
            f.sets.push(hz);
            if f.follow {
                f.state.freq_hz = hz.round();
            }
            Ok(())
        }
    }

    fn bridge(ptt: Option<bool>, follow: bool) -> (Bridge, Arc<Mutex<Fake>>) {
        let fake = Arc::new(Mutex::new(Fake {
            state: RigState {
                freq_hz: 7_030_123.0,
                mode: RigMode::CwR,
                ptt,
            },
            follow,
            sets: Vec::new(),
        }));
        (
            Bridge::new(
                Box::new(Shared(fake.clone())),
                8765,
                vec!["https://page.example".into()],
                1000,
            ),
            fake,
        )
    }

    fn get(path: &str, extra: &[(&str, &str)]) -> Request {
        let mut headers = vec![("host".to_string(), "127.0.0.1:8765".to_string())];
        headers.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        Request {
            method: "GET".into(),
            path: path.into(),
            query: String::new(),
            headers,
            body: Vec::new(),
        }
    }

    fn tune(b: &Bridge, hz: &str) -> Response {
        let key: Value =
            serde_json::from_str(&b.handle(&get("/api/rig/key", &[])).unwrap().body).unwrap();
        let mut r = get(
            "/api/rig/tune",
            &[("x-cw-rig", key["key"].as_str().unwrap())],
        );
        r.method = "POST".into();
        r.body = format!("{{\"freq_hz\":{hz}}}").into_bytes();
        b.handle(&r).unwrap()
    }

    #[test]
    fn the_state_names_cw_r_and_the_ptt() {
        let (b, _) = bridge(Some(false), true);
        let r = b.handle(&get("/api/rig/state", &[])).unwrap();
        assert_eq!(r.status, 200);
        let v: Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(v["mode"], "CW-R");
        assert_eq!(v["ptt"], false);
        assert!((v["freq_hz"].as_f64().unwrap() - 7_030_123.0).abs() < 1e-6);
    }

    #[test]
    fn a_tune_sets_the_radio_and_reads_it_back() {
        let (b, fake) = bridge(Some(false), true);
        let r = tune(&b, "7030200");
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(fake.lock().unwrap().sets, vec![7_030_200.0]);
    }

    #[test]
    fn a_key_serves_one_tune_and_a_missing_key_is_refused() {
        let (b, fake) = bridge(Some(false), true);
        let mut r = get("/api/rig/tune", &[]);
        r.method = "POST".into();
        r.body = b"{\"freq_hz\":7030200}".to_vec();
        assert_eq!(b.handle(&r).unwrap().status, 403);
        r.headers.push(("x-cw-rig".into(), "nope".into()));
        assert_eq!(b.handle(&r).unwrap().status, 403);
        assert!(fake.lock().unwrap().sets.is_empty());
    }

    #[test]
    fn a_transmitting_or_silent_radio_is_not_set() {
        for (ptt, why) in [(Some(true), "transmitting"), (None, "ptt unknown")] {
            let (b, fake) = bridge(ptt, true);
            let r = tune(&b, "7030200");
            assert_eq!(r.status, 403);
            assert!(r.body.contains(why), "{}", r.body);
            assert!(fake.lock().unwrap().sets.is_empty());
        }
    }

    #[test]
    fn out_of_range_and_a_radio_that_does_not_follow_are_refused() {
        let (b, fake) = bridge(Some(false), true);
        for hz in ["10", "99000000", "null", "-5"] {
            assert_eq!(tune(&b, hz).status, 400, "{hz}");
        }
        assert!(fake.lock().unwrap().sets.is_empty());
        let (b, _) = bridge(Some(false), false);
        let r = tune(&b, "7032000");
        assert_eq!(r.status, 502);
        assert!(r.body.contains("read back"), "{}", r.body);
    }

    #[test]
    fn host_origin_and_site_are_checked_and_a_listed_origin_gets_cors() {
        let (b, _) = bridge(Some(false), true);
        let bad_host = Request {
            headers: vec![("host".into(), "evil.example:8765".into())],
            ..get("/api/rig/state", &[])
        };
        assert_eq!(b.handle(&bad_host).unwrap().status, 403);
        let foreign = get("/api/rig/state", &[("origin", "http://evil.example")]);
        assert_eq!(b.handle(&foreign).unwrap().status, 403);
        let cross = get("/api/rig/state", &[("sec-fetch-site", "cross-site")]);
        assert_eq!(b.handle(&cross).unwrap().status, 403);
        let listed = get(
            "/api/rig/state",
            &[
                ("origin", "https://page.example"),
                ("sec-fetch-site", "cross-site"),
            ],
        );
        let r = b.handle(&listed).unwrap();
        assert_eq!(r.status, 200);
        assert!(r.headers.contains(&(
            "Access-Control-Allow-Origin".into(),
            "https://page.example".into()
        )));
        let mut pre = get(
            "/api/rig/tune",
            &[
                ("origin", "https://page.example"),
                ("access-control-request-private-network", "true"),
            ],
        );
        pre.method = "OPTIONS".into();
        let r = b.handle(&pre).unwrap();
        assert_eq!(r.status, 204);
        assert!(r
            .headers
            .contains(&("Access-Control-Allow-Private-Network".into(), "true".into())));
        let own = get("/api/rig/state", &[("origin", "http://localhost:8765")]);
        let r = b.handle(&own).unwrap();
        assert!(
            r.status == 200
                && !r
                    .headers
                    .iter()
                    .any(|(k, _)| k.starts_with("Access-Control-Allow-Origin"))
        );
    }

    #[test]
    fn requests_over_the_rate_get_429_and_other_paths_are_not_ours() {
        let (_, fake) = bridge(Some(false), true);
        let b = Bridge::new(Box::new(Shared(fake)), 8765, Vec::new(), 20);
        let n = (0..40)
            .filter(|_| b.handle(&get("/api/rig/key", &[])).unwrap().status == 429)
            .count();
        assert!(n > 0);
        assert!(b.handle(&get("/index.html", &[])).is_none());
        let mut d = get("/api/rig/state", &[]);
        d.method = "DELETE".into();
        let b2 = bridge(Some(false), true).0;
        assert_eq!(b2.handle(&d).unwrap().status, 405);
    }

    #[test]
    fn keys_are_long_and_different() {
        let (a, b) = (random_key(), random_key());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }

    // ---- spots (T41.7a) ----

    fn spots_bridge(rate: u32) -> (Bridge, u16) {
        let fake = Arc::new(Mutex::new(Fake {
            state: RigState {
                freq_hz: 7_030_123.0,
                mode: RigMode::Cw,
                ptt: Some(false),
            },
            follow: true,
            sets: Vec::new(),
        }));
        let server = SpotServer::start(ServerConfig {
            port: 0,
            step: Duration::from_millis(5),
            ..ServerConfig::default()
        })
        .unwrap();
        let tcp = server.port();
        (
            Bridge::new(
                Box::new(Shared(fake)),
                8765,
                vec!["https://page.example".into()],
                rate,
            )
            .with_spots(server, "SP0XXX"),
            tcp,
        )
    }

    fn spots_key(b: &Bridge) -> String {
        let r = b.handle(&get("/api/spots/key", &[])).unwrap();
        assert_eq!(r.status, 200, "{}", r.body);
        serde_json::from_str::<Value>(&r.body).unwrap()["key"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn post(b: &Bridge, key: Option<&str>, body: &str) -> Response {
        let extra: Vec<(&str, &str)> = key.map(|k| ("x-cw-spots", k)).into_iter().collect();
        let mut r = get("/api/spots", &extra);
        r.method = "POST".into();
        r.body = body.as_bytes().to_vec();
        b.handle(&r).unwrap()
    }

    const ONE: &str =
        r#"{"spots":[{"call":"SP9ABC","freq_hz":7010100,"snr_db":14.4,"wpm":25.2,"cq":true}]}"#;

    /// A logger: connects, logs in, and reads until `pred`.
    fn logger(port: u16, pred: impl Fn(&str) -> bool) -> (std::net::TcpStream, String) {
        use std::io::{Read, Write};
        let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        let mut got = String::new();
        let t0 = Instant::now();
        let mut sent_login = false;
        let mut b = [0u8; 512];
        while !pred(&got) && t0.elapsed() < Duration::from_secs(5) {
            if let Ok(n) = c.read(&mut b) {
                got.push_str(&String::from_utf8_lossy(&b[..n]));
            }
            if !sent_login && got.contains("Login:") {
                c.write_all(b"n1mm\r\n").unwrap();
                sent_login = true;
            }
        }
        (c, got)
    }

    #[test]
    fn without_a_spots_port_the_state_says_off_and_the_rest_is_not_there() {
        let (b, _) = bridge(Some(false), true);
        let v: Value =
            serde_json::from_str(&b.handle(&get("/api/spots/state", &[])).unwrap().body).unwrap();
        assert_eq!(v["enabled"], false);
        assert_eq!(b.handle(&get("/api/spots/key", &[])).unwrap().status, 404);
        assert_eq!(post(&b, Some("x"), ONE).status, 403);
    }

    #[test]
    fn a_post_with_a_session_key_reaches_a_logged_in_logger_as_a_cluster_line() {
        let (b, tcp) = spots_bridge(1000);
        let (_c, got) = logger(tcp, |g| g.contains("elcome"));
        assert!(got.contains("elcome"), "{got:?}");
        let key = spots_key(&b);
        let r = post(&b, Some(&key), ONE);
        assert_eq!(r.status, 200, "{}", r.body);
        let v: Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(
            (v["accepted"].as_u64(), v["dropped"].as_u64()),
            (Some(1), Some(0))
        );
        // the key is not used up: a second post with it is accepted too
        assert_eq!(post(&b, Some(&key), ONE).status, 200);
        // the server thread writes the lines on its next step: wait for the count
        let t0 = Instant::now();
        let st = loop {
            let st: Value =
                serde_json::from_str(&b.handle(&get("/api/spots/state", &[])).unwrap().body)
                    .unwrap();
            if st["sent"].as_u64().unwrap() >= 2 || t0.elapsed() > Duration::from_secs(5) {
                break st;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(st["enabled"], true);
        assert_eq!(st["port"].as_u64(), Some(u64::from(tcp)));
        assert!(st["sent"].as_u64().unwrap() >= 2, "{st}");
    }

    #[test]
    fn the_line_the_logger_gets_is_made_by_the_bridge() {
        use std::io::Read;
        let (b, tcp) = spots_bridge(1000);
        let (mut c, _) = logger(tcp, |g| g.contains("elcome"));
        let key = spots_key(&b);
        assert_eq!(post(&b, Some(&key), ONE).status, 200);
        let mut got = String::new();
        let mut buf = [0u8; 256];
        let t0 = Instant::now();
        while !got.contains("DX de") && t0.elapsed() < Duration::from_secs(5) {
            if let Ok(n) = c.read(&mut buf) {
                got.push_str(&String::from_utf8_lossy(&buf[..n]));
            }
        }
        let line = got.lines().find(|l| l.starts_with("DX de")).unwrap();
        assert!(line.starts_with("DX de SP0XXX-#:"), "{line:?}");
        assert!(
            line.contains("7010.1") && line.contains(" SP9ABC "),
            "{line:?}"
        );
        assert!(
            line.contains("14 dB") && line.contains("25 WPM") && line.contains(" CQ "),
            "{line:?}"
        );
        assert!(line.trim_end().ends_with('Z'), "{line:?}");
    }

    #[test]
    fn a_missing_or_wrong_session_key_and_a_foreign_origin_are_refused_and_nothing_is_sent() {
        let (b, tcp) = spots_bridge(1000);
        let key = spots_key(&b);
        assert_eq!(post(&b, None, ONE).status, 403);
        assert_eq!(post(&b, Some("nope"), ONE).status, 403);
        // the key of a tune is not a spots key
        let tune_key: Value =
            serde_json::from_str(&b.handle(&get("/api/rig/key", &[])).unwrap().body).unwrap();
        assert_eq!(
            post(&b, Some(tune_key["key"].as_str().unwrap()), ONE).status,
            403
        );
        let mut r = get(
            "/api/spots",
            &[("x-cw-spots", &key), ("origin", "http://evil.example")],
        );
        r.method = "POST".into();
        r.body = ONE.as_bytes().to_vec();
        assert_eq!(b.handle(&r).unwrap().status, 403);
        let mut r = Request {
            headers: vec![
                ("host".into(), "evil.example:8765".into()),
                ("x-cw-spots".into(), key.clone()),
            ],
            ..get("/api/spots", &[])
        };
        r.method = "POST".into();
        r.body = ONE.as_bytes().to_vec();
        assert_eq!(b.handle(&r).unwrap().status, 403);
        let st: Value =
            serde_json::from_str(&b.handle(&get("/api/spots/state", &[])).unwrap().body).unwrap();
        assert_eq!(st["sent"], 0);
        let _ = tcp;
    }

    #[test]
    fn a_wrong_field_refuses_the_whole_post() {
        let (b, _) = spots_bridge(1000);
        let key = spots_key(&b);
        let good = r#"{"call":"SP9ABC","freq_hz":7010100}"#;
        for (bad, why) in [
            (r#"{"call":"sp9 abc","freq_hz":7010100}"#, "call"),
            (r#"{"call":"AB","freq_hz":7010100}"#, "call"),
            (r#"{"call":"SP9ABC\r\nDX de X","freq_hz":7010100}"#, "call"),
            (r#"{"call":"SP9ABC","freq_hz":10}"#, "range"),
            (r#"{"call":"SP9ABC","freq_hz":99000000}"#, "range"),
            (r#"{"call":"SP9ABC","freq_hz":"7010100"}"#, "range"),
            (r#"{"call":"SP9ABC"}"#, "range"),
            (
                r#"{"call":"SP9ABC","freq_hz":7010100,"snr_db":"loud"}"#,
                "number",
            ),
            (r#"{"call":"SP9ABC","freq_hz":7010100,"cq":"yes"}"#, "cq"),
        ] {
            let r = post(&b, Some(&key), &format!("{{\"spots\":[{good},{bad}]}}"));
            assert_eq!(r.status, 400, "{bad}");
            assert!(r.body.contains(why), "{bad}: {}", r.body);
        }
        for body in [r#"{"spots":[]}"#, r#"{"spots":"x"}"#, "{}", "nope", "[]"] {
            assert_eq!(post(&b, Some(&key), body).status, 400, "{body}");
        }
        let nine = format!(
            "{{\"spots\":[{}]}}",
            [good; MAX_SPOTS_PER_POST + 1].join(",")
        );
        assert_eq!(post(&b, Some(&key), &nine).status, 400);
        let st: Value =
            serde_json::from_str(&b.handle(&get("/api/spots/state", &[])).unwrap().body).unwrap();
        assert_eq!(st["sent"], 0, "nothing of a refused post was sent");
        // numbers are clipped, not refused, and an absent snr is simply unknown
        let r = post(
            &b,
            Some(&key),
            r#"{"spots":[{"call":"SP9ABC","freq_hz":7010100,"snr_db":500,"wpm":-4}]}"#,
        );
        assert_eq!(r.status, 200, "{}", r.body);
    }

    #[test]
    fn spots_count_in_the_request_rate_of_the_bridge() {
        let (b, _) = spots_bridge(5);
        let key = spots_key(&b);
        let statuses: Vec<u16> = (0..8).map(|_| post(&b, Some(&key), ONE).status).collect();
        assert!(statuses.contains(&429), "{statuses:?}");
    }

    #[test]
    fn the_preflight_names_the_spots_header() {
        let (b, _) = spots_bridge(1000);
        let mut r = get("/api/spots", &[("origin", "https://page.example")]);
        r.method = "OPTIONS".into();
        let resp = b.handle(&r).unwrap();
        assert_eq!(resp.status, 204);
        assert!(resp
            .headers
            .iter()
            .any(|(k, v)| k == "Access-Control-Allow-Headers" && v.contains("X-CW-Spots")));
    }

    fn with_sdr() -> Bridge {
        let (b, _) = bridge(Some(false), true);
        b.with_sdr(SdrPlace::start("sim", 7_030_000.0, 96_000, None, true).unwrap())
    }

    fn sdr_set(b: &Bridge, key: Option<&str>, body: &str) -> Response {
        let mut r = get("/api/sdr/set", &[]);
        r.method = "POST".into();
        if let Some(k) = key {
            r.headers.push(("x-cw-sdr".into(), k.into()));
        }
        r.body = body.as_bytes().to_vec();
        b.handle(&r).unwrap()
    }

    #[test]
    fn without_the_receiver_the_sdr_paths_say_so() {
        let (b, _) = bridge(Some(false), true);
        for p in ["/api/sdr/state", "/api/sdr/audio", "/api/sdr/key"] {
            let r = b.handle(&get(p, &[])).unwrap();
            assert_eq!(r.status, 404, "{p}");
        }
        assert_eq!(sdr_set(&b, Some("x"), r#"{"agc":true}"#).status, 404);
    }

    #[test]
    fn the_state_and_the_audio_of_the_receiver_are_served_and_the_audio_is_binary() {
        let b = with_sdr();
        let r = b.handle(&get("/api/sdr/state", &[])).unwrap();
        assert_eq!(r.status, 200);
        let v: Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(v["rate"], 96_000);
        assert_eq!(v["name"], "Demo");
        let t0 = Instant::now();
        loop {
            let mut q = get("/api/sdr/audio", &[]);
            q.query = "since=0".into();
            let r = b.handle(&q).unwrap();
            assert_eq!(r.status, 200);
            let raw = r.raw.unwrap();
            assert!(r.body.is_empty());
            if raw.len() > 16 {
                assert_eq!((raw.len() - 16) % 2, 0);
                break;
            }
            assert!(t0.elapsed() < Duration::from_secs(10), "no audio");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn the_hour_of_a_sample_is_a_header_a_page_of_another_origin_may_read() {
        assert_eq!(clock_headers(None), []);
        let h = clock_headers(Some("24000 1795867240.500".into()));
        assert!(h.contains(&("X-CW-Clock".into(), "24000 1795867240.500".into())));
        assert!(h.contains(&("Access-Control-Expose-Headers".into(), "X-CW-Clock".into())));
        let mut raw = 512u64.to_le_bytes().to_vec();
        raw.extend_from_slice(&[0; 8]);
        assert_eq!(chunk_end(&raw), 512);
        raw.extend_from_slice(&[0; 200]);
        assert_eq!(chunk_end(&raw), 612);
        assert_eq!(chunk_end(&[]), 0);
        assert_eq!((chunk_start(&raw), chunk_start(&[])), (512, 0));
        // sound is missing (T44.43)
        assert_eq!(sound_headers(None, None), []);
        let h = sound_headers(
            Some("24000 1795867240.500".into()),
            Some("12000:3.000".into()),
        );
        assert!(h.contains(&("X-CW-Clock".into(), "24000 1795867240.500".into())));
        assert!(h.contains(&("X-CW-Holes".into(), "12000:3.000".into())));
        let expose: Vec<_> = h.iter().filter(|h| h.0.starts_with("Access")).collect();
        assert_eq!(expose.len(), 1);
        assert_eq!(expose[0].1, "X-CW-Clock, X-CW-Holes");
    }

    #[test]
    fn the_settings_need_a_session_key_and_a_checked_body() {
        let b = with_sdr();
        assert_eq!(sdr_set(&b, None, r#"{"dial_hz":7031000}"#).status, 403);
        assert_eq!(
            sdr_set(&b, Some("nope"), r#"{"dial_hz":7031000}"#).status,
            403
        );
        let k: Value =
            serde_json::from_str(&b.handle(&get("/api/sdr/key", &[])).unwrap().body).unwrap();
        let key = k["key"].as_str().unwrap();
        for (body, status) in [
            (r#"{"dial_hz":10}"#, 400),
            (r#"{"bias_t":true}"#, 400),
            ("{}", 400),
            ("nope", 400),
            (r#"{"dial_hz":7031000}"#, 200),
            // the key serves every post until it runs out (as the spots key)
            (r#"{"gain_db":20,"agc":false}"#, 200),
        ] {
            assert_eq!(sdr_set(&b, Some(key), body).status, status, "{body}");
        }
        let v: Value =
            serde_json::from_str(&b.handle(&get("/api/sdr/state", &[])).unwrap().body).unwrap();
        // the dial reaches the receiver at its next read
        let t0 = Instant::now();
        let mut dial = v["dial_hz"].as_f64().unwrap();
        while (dial - 7_031_000.0).abs() > 0.5 && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(100));
            let v: Value =
                serde_json::from_str(&b.handle(&get("/api/sdr/state", &[])).unwrap().body).unwrap();
            dial = v["dial_hz"].as_f64().unwrap();
        }
        assert!((dial - 7_031_000.0).abs() < 0.5, "{dial}");
    }

    /// T44.41: the request to open the receiver again has the checks of the settings, and one that works is left alone.
    #[test]
    fn to_open_the_receiver_again_needs_a_session_key_and_leaves_one_that_works_alone() {
        let post = |b: &Bridge, headers: &[(&str, &str)]| {
            let mut r = get("/api/sdr/open", headers);
            r.method = "POST".into();
            b.handle(&r).unwrap()
        };
        let (without, _) = bridge(Some(false), true);
        assert_eq!(post(&without, &[("x-cw-sdr", "x")]).status, 404);
        let b = with_sdr();
        assert_eq!(post(&b, &[]).status, 403);
        assert_eq!(post(&b, &[("x-cw-sdr", "nope")]).status, 403);
        assert_eq!(b.handle(&get("/api/sdr/open", &[])).unwrap().status, 405);
        let k: Value =
            serde_json::from_str(&b.handle(&get("/api/sdr/key", &[])).unwrap().body).unwrap();
        let key = k["key"].as_str().unwrap();
        let evil = [("x-cw-sdr", key), ("origin", "https://evil.example")];
        assert_eq!(post(&b, &evil).status, 403);
        let r = post(&b, &[("x-cw-sdr", key)]);
        assert_eq!((r.status, r.body.as_str()), (200, r#"{"opening":false}"#));
    }

    #[test]
    fn a_page_of_another_origin_is_refused_for_the_sdr_paths_as_for_the_radio() {
        let b = with_sdr();
        let r = b
            .handle(&get(
                "/api/sdr/state",
                &[("origin", "https://evil.example")],
            ))
            .unwrap();
        assert_eq!(r.status, 403);
        let r = b
            .handle(&get(
                "/api/sdr/state",
                &[("origin", "https://page.example")],
            ))
            .unwrap();
        assert_eq!(r.status, 200);
        assert!(r
            .headers
            .iter()
            .any(|(k, v)| k == "Access-Control-Allow-Origin" && v == "https://page.example"));
    }
}
