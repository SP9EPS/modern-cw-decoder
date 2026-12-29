//! Spots for a logger (M41, T41.4c): the telnet server of `cw-spots` and the feed from the engine's events.
//!
//! The feed ([`SpotsFeed`]) is the same chain as `cw-cli decode --spots-port`: characters of a channel with its radio frequency, SNR and
//! speed → `LiveReadings` → `SpotStream` (the provisional rule of T41.3) → one DX-cluster line per spot. It reads the radio frequency
//! the window has (a fresh reading or the typed one); with none, or with the radio transmitting or being tuned, characters give no
//! spot. The server ([`SpotsLink`]) listens on `127.0.0.1` only and only while the setting is on.

use cw_engine::engine::EngineEvent;
use cw_engine::utc::StreamClock;
use cw_spots::format_spot_unix;
use cw_spots::server::{ServerConfig, ServerStats, SpotServer};

/// What turns an audio tone into a radio frequency: the radio's state and the display convention.
pub use cw_spots::feed::RfMap;

/// How long a changed setting (a port or callsign being typed) must stay the same before the server is restarted for it.
const RESTART_AFTER: std::time::Duration = std::time::Duration::from_millis(600);

/// Engine events in, DX-cluster lines out (no sockets): the shared feed of `cw-spots` and the node the lines are made for.
pub struct SpotsFeed {
    feed: cw_spots::feed::SpotsFeed,
    node: String,
}

impl SpotsFeed {
    /// A feed for the node `node` (already cleaned, see `cw_spots::clean_node`); `clock` is the clock of the stream,
    /// or the Unix time of stream time 0.
    pub fn new(node: &str, clock: impl Into<StreamClock>) -> Self {
        Self {
            feed: cw_spots::feed::SpotsFeed::new(node, clock),
            node: node.to_string(),
        }
    }

    /// Starts over for a new stream (see `cw_spots::feed::SpotsFeed::reset`).
    pub fn reset(&mut self, clock: impl Into<StreamClock>) {
        self.feed.reset(clock);
    }

    /// The clock of the same stream knows more now (see `cw_spots::feed::SpotsFeed::set_clock`).
    pub fn set_clock(&mut self, clock: StreamClock) {
        self.feed.set_clock(clock);
    }

    /// Takes readings made elsewhere (the band mode of an SDR); returns the lines to publish.
    pub fn readings(&mut self, rs: Vec<cw_spots::Reading>, now_unix: Option<f64>) -> Vec<String> {
        self.feed
            .readings(rs, now_unix)
            .into_iter()
            .filter_map(|p| format_spot_unix(&p.line, &self.node, p.unix_s))
            .collect()
    }

    /// Takes one engine event (see `cw_spots::feed::SpotsFeed::event`); returns the lines to publish.
    pub fn event(
        &mut self,
        ev: &EngineEvent,
        rf: Option<&RfMap>,
        own_tx: impl Fn(f64) -> bool,
    ) -> Vec<String> {
        self.feed
            .event(ev, rf, own_tx)
            .into_iter()
            .filter_map(|p| format_spot_unix(&p.line, &self.node, p.unix_s))
            .collect()
    }
}

/// Why the server could not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpotsStartError {
    /// The port is used by another program (the usual case: a DX cluster client or a second decoder).
    pub in_use: bool,
    /// The system's description (English, for the tooltip).
    pub text: String,
}

/// The running server and its feed.
pub struct SpotsLink {
    server: SpotServer,
    feed: SpotsFeed,
}

impl SpotsLink {
    /// Starts listening on `127.0.0.1:port`. The error text is for the operator (the port is in use, ...).
    pub fn start(port: u16, node: &str, clock: StreamClock) -> Result<Self, SpotsStartError> {
        let server = SpotServer::start(ServerConfig {
            port,
            ..ServerConfig::default()
        })
        .map_err(|e| SpotsStartError {
            in_use: matches!(&e, cw_spots::server::ServerError::Bind { source, .. } if source.kind() == std::io::ErrorKind::AddrInUse),
            text: e.to_string(),
        })?;
        Ok(Self {
            server,
            feed: SpotsFeed::new(node, clock),
        })
    }

    /// Passes the lines of one engine event to the clients (never waits for one).
    pub fn event(&mut self, ev: &EngineEvent, rf: Option<&RfMap>, own_tx: impl Fn(f64) -> bool) {
        for l in self.feed.event(ev, rf, own_tx) {
            self.server.publish(&l);
        }
    }

    /// Passes the lines of readings made elsewhere to the clients (never waits for one).
    pub fn readings(&mut self, rs: Vec<cw_spots::Reading>, now_unix: Option<f64>) {
        for l in self.feed.readings(rs, now_unix) {
            self.server.publish(&l);
        }
    }

    /// A new capture began: the feed starts over (see [`SpotsFeed::reset`]); the clients stay connected.
    pub fn reset(&mut self, clock: impl Into<StreamClock>) {
        self.feed.reset(clock);
    }

    /// The clock of the same stream knows more now (see `cw_spots::feed::SpotsFeed::set_clock`).
    pub fn set_clock(&mut self, clock: StreamClock) {
        self.feed.set_clock(clock);
    }

    /// The counters of the server (clients, lines sent, what was dropped).
    pub fn stats(&self) -> ServerStats {
        self.server.stats()
    }

    /// The port the server listens on (tests start it on port 0).
    #[cfg(test)]
    pub fn port(&self) -> u16 {
        self.server.port()
    }
}

/// The radio reading characters may be given frequencies from: only while a live capture runs, fresh, and while the radio is not being
/// tuned by the window.
fn usable_reading(
    live: bool,
    reading: Option<crate::rig::RigReading>,
    tuning: bool,
) -> Option<crate::rig::RigReading> {
    reading.filter(|r| live && !r.stale() && !tuning)
}

impl crate::app::CwApp {
    /// Keeps the spot server as the settings say: listening while the setting is on and the callsign is a valid one (the node is the
    /// callsign with `-#`), nothing otherwise (so no socket is open with the setting off). Once per frame; a start that failed is not
    /// retried until the port, the callsign or the switch changes.
    pub(crate) fn sync_spots(&mut self, ctx: &egui::Context) {
        if self.sync_spots_at(std::time::Instant::now()) {
            ctx.request_repaint_after(RESTART_AFTER);
        }
        self.spots_follow_clock();
    }

    /// [`Self::sync_spots`] at the moment `now`. A server is started (or restarted) only when the wanted port and node have stayed the same
    /// for [`RESTART_AFTER`], so typing a callsign or dragging the port does not restart it at every step; turning it off is at once.
    /// Returns whether a change is waiting for that time.
    pub(crate) fn sync_spots_at(&mut self, now: std::time::Instant) -> bool {
        let node =
            cw_spots::clean_call(self.extra.my_call.trim()).and_then(|c| cw_spots::clean_node(&c));
        let want = (self.extra.spots_enabled)
            .then(|| node.map(|n| (self.extra.spots_port, n)))
            .flatten();
        if want == self.spots_for {
            self.spots_pending = None;
            return false;
        }
        if want.is_some() {
            match &self.spots_pending {
                Some((w, t)) if *w == want => {
                    if now.duration_since(*t) < RESTART_AFTER {
                        return true;
                    }
                }
                _ => {
                    self.spots_pending = Some((want, now));
                    return true;
                }
            }
        }
        self.spots_pending = None;
        self.spots_for = want.clone();
        self.spots_error = None;
        self.spots = None;
        let Some((port, node)) = want else {
            return false;
        };
        match SpotsLink::start(port, &node, self.spots_clock_start()) {
            Ok(l) => {
                self.spots = Some(l);
                self.spots_anchor = self.utc_anchor.clone();
            }
            Err(e) => self.spots_error = Some(e),
        }
        false
    }

    /// The clock of the stream when the window knows it, else one by which its time is now.
    fn spots_clock_start(&self) -> StreamClock {
        self.utc_anchor.clone().unwrap_or_else(|| {
            let now = crate::app::system_unix_s().unwrap_or(0.0);
            (now - self.state.stream_time_s).into()
        })
    }

    /// A new capture (a new anchor of the window's clock) starts the feed over, so that times are right and nothing of the earlier
    /// stream (channel numbers, stream time) is mixed with the new one.
    fn spots_follow_clock(&mut self) {
        if self.spots.is_some() && self.utc_anchor != self.spots_anchor {
            let clock = self.spots_clock_start();
            let same = self.spots_anchor.as_ref();
            let same = same.is_some_and(|before| clock.goes_on(before));
            match self.spots.as_mut() {
                // (the same stream: its receiver came back after an outage)
                Some(l) if same => l.set_clock(clock),
                Some(l) => l.reset(clock),
                None => {}
            }
            self.spots_anchor = self.utc_anchor.clone();
        }
    }

    /// Feeds one engine event to the spot server (before the window applies it). Only a live capture gives spots: a file runs faster than
    /// the clock, and the stations of the Demo are not on the air. No fresh radio frequency, the radio transmitting or being tuned gives
    /// characters no spot.
    pub(crate) fn feed_spots(&mut self, ev: &EngineEvent) {
        let live = self.live_source() && self.worker.is_some() && !self.demo_receives();
        self.feed_spots_with(ev, live);
    }

    /// [`Self::feed_spots`] with the live-capture condition given (tests).
    fn feed_spots_with(&mut self, ev: &EngineEvent, live: bool) {
        // spots are for CW: the characters of an RTTY channel are no callsigns of a CW signal on this frequency
        if self.spots.is_none() || self.extra.rtty_enabled {
            return;
        }
        self.spots_follow_clock();
        // the transmit gate is fed once per frame, before the events: a transmission that began since then counts from now
        self.feed_tx_gate();
        let reading = usable_reading(live, self.rig_reading(), self.rig_pending.is_some());
        let conv = self.rig_convention();
        let ev = self.state.shifted_for_feed(ev);
        let tx = &self.state.tx;
        let map = reading.as_ref().map(|r| RfMap {
            state: &r.state,
            conv: &conv,
        });
        if let Some(link) = self.spots.as_mut() {
            link.event(&ev, map.as_ref(), |t| tx.covers(t));
        }
    }

    /// Band mode (T44.13): the callsign readings the tracks made go to the spot server, each with the exact radio frequency of its track.
    /// Only while the server runs and the band is a real one; else the readings are taken and dropped, so that they do not pile up.
    pub(crate) fn feed_band_spots(&mut self) {
        let Some(run) = self.band.as_ref() else {
            return;
        };
        let Some((rs, now)) = run.with_view(|v| (std::mem::take(&mut v.readings), v.now_unix))
        else {
            return;
        };
        let demo = self.demo_receives();
        if let Some(l) = self.spots.as_mut().filter(|_| !demo) {
            l.readings(rs, Some(now));
        }
    }

    /// What the spot server is doing now: `None` while the setting is off (or a restart waits for the settings to settle).
    pub(crate) fn spots_state(&self) -> Option<SpotsState> {
        if !self.extra.spots_enabled || self.spots_pending.is_some() {
            return None;
        }
        if let Some(e) = &self.spots_error {
            return Some(SpotsState::Failed(e.clone()));
        }
        let Some(link) = &self.spots else {
            return Some(SpotsState::NoCall);
        };
        // the band mode of an SDR has the radio frequency of every track itself (the centre of the stream plus the offset)
        let band = self.band.is_some();
        // spots are made only while a live capture of CW runs
        let live = self.live_source() && self.worker.is_some() && !self.extra.rtty_enabled;
        if self.demo_receives() {
            return Some(SpotsState::Demo);
        }
        if !(band || live) {
            return Some(SpotsState::NotLive);
        }
        if !band && !self.rig_reading().is_some_and(|r| !r.stale()) {
            return Some(SpotsState::NoQrg);
        }
        let st = link.stats();
        Some(SpotsState::Running {
            clients: st.logged_in,
            sent: st.sent,
        })
    }

    /// The state of the spot server as one sentence (the tab and the hover text of the bar): `None` while the setting is off.
    pub(crate) fn spots_status_text(&self) -> Option<String> {
        use crate::strings::{fill, s as txt};
        let port = self.extra.spots_port.to_string();
        Some(match self.spots_state()? {
            SpotsState::Failed(e) if e.in_use => fill(txt().spots_busy, &[&port]),
            SpotsState::Failed(e) => fill(txt().spots_failed, &[&port, &e.text]),
            SpotsState::NoCall => fill(txt().spots_no_call, &[txt().tab_mycall]),
            // (after the click on Start there is nothing to press)
            SpotsState::NotLive if self.starting() => txt().spots_bar_wait.to_string(),
            SpotsState::NotLive => txt().spots_wait_live.to_string(),
            SpotsState::Demo => txt().spots_demo.to_string(),
            SpotsState::NoQrg => txt().spots_no_qrg.to_string(),
            SpotsState::Running { clients, sent } => {
                fill(txt().spots_bar, &[&clients.to_string(), &sent.to_string()])
            }
        })
    }

    /// The state of the spot server for the bars, short (the sentence is the hover text): `None` while the setting is off.
    pub(crate) fn spots_bar_text(&self) -> Option<String> {
        use crate::strings::{fill, s as txt};
        let port = self.extra.spots_port.to_string();
        Some(match self.spots_state()? {
            SpotsState::Failed(e) if e.in_use => fill(txt().spots_busy, &[&port]),
            SpotsState::Failed(e) => fill(txt().spots_failed, &[&port, &e.text]),
            SpotsState::Running { clients, sent } => fill(
                txt().spots_bar_short,
                &[&clients.to_string(), &sent.to_string()],
            ),
            // the stations of the demo never give a spot: nothing is waited for
            SpotsState::Demo => txt().spots_bar_demo.to_string(),
            _ => txt().spots_bar_wait.to_string(),
        })
    }

    /// The colour class of the spot state: an error, a wait (the switch is on but nothing is made) or fine.
    pub(crate) fn spots_colour(&self) -> Option<egui::Color32> {
        Some(match self.spots_state()? {
            SpotsState::Failed(_) => self.theme.error,
            SpotsState::Running { .. } => return None,
            _ => self.theme.warn,
        })
    }
}

/// What the spot server is doing (the texts are made from it, see `spots_status_text`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SpotsState {
    /// The server could not start (the port is in use, ...).
    Failed(SpotsStartError),
    /// No valid callsign yet, so there is no node and no server.
    NoCall,
    /// The server listens, but no live CW capture runs (stopped, a file, RTTY).
    NotLive,
    /// The Demo of the SDR is received: its stations are not on the air.
    Demo,
    /// A live capture runs, but the radio frequency is not fresh.
    NoQrg,
    /// Spots are made: loggers logged in and lines sent.
    Running {
        /// Loggers logged in now.
        clients: usize,
        /// Spot lines sent so far.
        sent: u64,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use cw_core::decoder::DecodedChar;
    use cw_core::token::{encode, SPACE};
    use cw_engine::engine::ChannelInfo;
    use cw_rig::{Convention, RigState};
    use cw_rig::{DisplayKind, RigMode};
    use std::io::{Read, Write};

    fn state(freq_hz: f64) -> RigState {
        RigState {
            freq_hz,
            mode: RigMode::Cw,
            ptt: None,
        }
    }

    const CONV: Convention = Convention {
        display: DisplayKind::Signal,
        pitch_hz: 600.0,
    };

    fn status(t: f64, ids: &[u32]) -> EngineEvent {
        EngineEvent::Status {
            stream_time_s: t,
            channels: ids
                .iter()
                .map(|&c| ChannelInfo {
                    channel: c,
                    freq_hz: 700.0,
                    wpm: Some(25.0),
                    key_silence_s: None,
                    snr_db: Some(15.0),
                })
                .collect(),
            recording_s: None,
            input_peak_dbfs: -30.0,
        }
    }

    /// The characters of `text` of channel `ch`, 0.3 s apart from `t0`.
    fn chars(ch: u32, text: &str, t0: f64) -> Vec<EngineEvent> {
        text.chars()
            .enumerate()
            .map(|(i, c)| {
                let tok = if c == ' ' {
                    SPACE
                } else {
                    encode(&c.to_string()).unwrap()[0]
                };
                EngineEvent::Char {
                    channel: ch,
                    ch: DecodedChar::new(tok, t0 + 0.3 * i as f64, 0.95),
                }
            })
            .collect()
    }

    /// Two channels read `CQ TEST SP9ABC` one after the other (readings that overlap in time count once); returns the lines the feed gave.
    fn scene(
        feed: &mut SpotsFeed,
        rf: Option<&RfMap>,
        own_tx: impl Fn(f64) -> bool + Copy,
    ) -> Vec<String> {
        let mut out = Vec::new();
        out.extend(feed.event(&status(10.0, &[1, 2]), rf, own_tx));
        for (ch, t0) in [(1, 10.0), (2, 30.0)] {
            for e in chars(ch, "CQ TEST SP9ABC SP9ABC", t0) {
                out.extend(feed.event(&e, rf, own_tx));
            }
        }
        // the gap after the last character ends both transmissions
        out.extend(feed.event(&status(60.0, &[1, 2]), rf, own_tx));
        out
    }

    #[test]
    fn two_readings_of_a_call_give_one_spot_line_at_the_radio_frequency() {
        let st = state(7_010_000.0);
        let map = RfMap {
            state: &st,
            conv: &CONV,
        };
        let mut feed = SpotsFeed::new("SP0XXX", 1_795_867_200.0);
        let lines = scene(&mut feed, Some(&map), |_| false);
        assert_eq!(lines.len(), 1, "{lines:?}");
        let l = &lines[0];
        assert!(l.starts_with("DX de SP0XXX-#:"), "{l:?}");
        assert!(l.contains(" SP9ABC ") && l.contains(" CQ "), "{l:?}");
        // tone 700 Hz at pitch 600 Hz on 7010.000: the signal is on 7010.100
        assert!(l.contains("7010.1"), "{l:?}");
        assert!(l.ends_with("Z\r\n"));
    }

    #[test]
    fn without_a_radio_frequency_there_is_no_spot() {
        let mut feed = SpotsFeed::new("SP0XXX", 0.0);
        assert!(scene(&mut feed, None, |_| false).is_empty());
    }

    #[test]
    fn the_operators_own_transmission_gives_no_spot() {
        let st = state(7_010_000.0);
        let map = RfMap {
            state: &st,
            conv: &CONV,
        };
        let mut feed = SpotsFeed::new("SP0XXX", 0.0);
        assert!(scene(&mut feed, Some(&map), |_| true).is_empty());
    }

    #[test]
    fn a_radio_in_a_mode_the_conversion_refuses_gives_no_spot() {
        let st = RigState {
            freq_hz: 7_010_000.0,
            mode: RigMode::Other,
            ptt: None,
        };
        let map = RfMap {
            state: &st,
            conv: &CONV,
        };
        let mut feed = SpotsFeed::new("SP0XXX", 0.0);
        assert!(scene(&mut feed, Some(&map), |_| false).is_empty());
    }

    fn login(port: u16) -> std::net::TcpStream {
        let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut got = Vec::new();
        let mut b = [0u8; 256];
        while !String::from_utf8_lossy(&got).contains("Login:") {
            let n = c.read(&mut b).unwrap();
            assert!(n > 0);
            got.extend_from_slice(&b[..n]);
        }
        c.write_all(b"n1mm\r\n").unwrap();
        c
    }

    #[test]
    fn a_logged_in_client_gets_the_spot_the_feed_made() {
        let mut link = SpotsLink::start(0, "SP0XXX", 1_795_867_200.0.into()).unwrap();
        let mut c = login(link.port());
        let st = state(7_010_000.0);
        let map = RfMap {
            state: &st,
            conv: &CONV,
        };
        // wait until the server has seen the login: the welcome text comes first
        let mut got = Vec::new();
        let mut b = [0u8; 512];
        while !String::from_utf8_lossy(&got).contains("elcome") {
            let n = c.read(&mut b).unwrap();
            assert!(n > 0);
            got.extend_from_slice(&b[..n]);
        }
        let mut evs = vec![status(10.0, &[1, 2])];
        for (ch, t0) in [(1, 10.0), (2, 30.0)] {
            evs.extend(chars(ch, "CQ TEST SP9ABC SP9ABC", t0));
        }
        evs.push(status(60.0, &[1, 2]));
        for e in &evs {
            link.event(e, Some(&map), |_| false);
        }
        while !String::from_utf8_lossy(&got).contains("DX de") || !got.ends_with(b"\n") {
            let n = c.read(&mut b).unwrap();
            assert!(
                n > 0,
                "connection closed: {:?}",
                String::from_utf8_lossy(&got)
            );
            got.extend_from_slice(&b[..n]);
        }
        let text = String::from_utf8_lossy(&got);
        assert!(
            text.contains("DX de SP0XXX-#:") && text.contains("SP9ABC"),
            "{text}"
        );
        assert_eq!(link.stats().sent, 1);
    }

    /// Lets the settings settle: the restart waits for [`RESTART_AFTER`] without a change.
    fn settle(app: &mut crate::app::CwApp) {
        let t0 = std::time::Instant::now();
        app.sync_spots_at(t0);
        app.sync_spots_at(t0 + RESTART_AFTER * 2);
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn app_with(dir: &str, settings: Settings) -> crate::app::CwApp {
        let d = cw_testkit::temp_dir().join(format!("cw-app-spots-{}-{dir}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        crate::app::CwApp::with_settings(settings, d.join("settings.json"))
    }

    #[test]
    fn the_server_is_off_by_default_and_opens_no_socket() {
        let s = Settings::default();
        assert!(!s.spots_enabled);
        let mut app = app_with("off", s);
        settle(&mut app);
        assert!(app.spots.is_none() && app.spots_error.is_none());
        assert_eq!(app.spots_status_text(), None);
    }

    #[test]
    fn the_server_needs_a_callsign_and_listens_only_while_the_setting_is_on() {
        let port = free_port();
        let mut app = app_with("on", Settings::default());
        app.extra.spots_enabled = true;
        app.extra.spots_port = port;
        settle(&mut app);
        assert!(app.spots.is_none(), "no callsign, no node");
        let t = crate::strings::s();
        assert_eq!(
            app.spots_status_text().as_deref(),
            Some(crate::strings::fill(t.spots_no_call, &[t.tab_mycall]).as_str())
        );
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
        app.extra.my_call = "SP0XXX".into();
        settle(&mut app);
        assert!(app.spots.is_some());
        assert!(
            std::net::TcpListener::bind(("127.0.0.1", port)).is_err(),
            "listening"
        );
        // no live capture: the server listens, but nothing is made, and the bar says so (a short text, the whole one on hover)
        assert_eq!(
            app.spots_status_text().as_deref(),
            Some(crate::strings::s().spots_wait_live)
        );
        assert_eq!(
            app.spots_bar_text().as_deref(),
            Some(crate::strings::s().spots_bar_wait)
        );
        assert_eq!(app.spots_colour(), Some(app.theme.warn));
        assert_eq!(app.spots_state(), Some(SpotsState::NotLive));
        app.extra.spots_enabled = false;
        settle(&mut app);
        assert!(app.spots.is_none());
        assert!(
            std::net::TcpListener::bind(("127.0.0.1", port)).is_ok(),
            "socket closed"
        );
    }

    #[test]
    fn a_port_in_use_is_a_message_not_a_crash_and_is_not_retried_every_frame() {
        let taken = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut app = app_with("busy", Settings::default());
        app.extra.spots_enabled = true;
        app.extra.my_call = "SP0XXX".into();
        app.extra.spots_port = taken.local_addr().unwrap().port();
        settle(&mut app);
        assert!(app.spots.is_none());
        let e = app.spots_error.clone().expect("an error text");
        assert_eq!(app.spots_colour(), Some(app.theme.error));
        assert!(matches!(app.spots_state(), Some(SpotsState::Failed(_))));
        assert!(app
            .spots_status_text()
            .unwrap()
            .contains(&app.extra.spots_port.to_string()));
        // freeing the port changes nothing until a setting changes
        drop(taken);
        settle(&mut app);
        assert!(app.spots.is_none() && app.spots_error.as_ref() == Some(&e));
        app.extra.spots_enabled = false;
        settle(&mut app);
        app.extra.spots_enabled = true;
        settle(&mut app);
        assert!(app.spots.is_some() && app.spots_error.is_none());
    }

    #[test]
    fn hostile_settings_files_end_in_a_usable_port() {
        let with = |port: u16| {
            Settings {
                spots_port: port,
                ..Settings::default()
            }
            .sanitized()
            .spots_port
        };
        assert_eq!(with(0), cw_spots::server::DEFAULT_PORT);
        assert_eq!(with(80), cw_spots::server::DEFAULT_PORT);
        assert_eq!(with(40_000), 40_000);
    }

    fn reading(age_s: f64) -> crate::rig::RigReading {
        crate::rig::RigReading {
            state: state(7_010_000.0),
            age_s,
            typed: false,
        }
    }

    #[test]
    fn a_reading_is_used_only_live_fresh_and_not_while_tuning() {
        assert!(usable_reading(true, Some(reading(0.5)), false).is_some());
        assert!(
            usable_reading(false, Some(reading(0.5)), false).is_none(),
            "a file"
        );
        assert!(
            usable_reading(true, Some(reading(5.0)), false).is_none(),
            "stale"
        );
        assert!(
            usable_reading(true, Some(reading(0.5)), true).is_none(),
            "tuning"
        );
        assert!(usable_reading(true, None, false).is_none(), "no radio");
    }

    fn scene_events() -> Vec<EngineEvent> {
        std::iter::once(status(10.0, &[1, 2]))
            .chain(chars(1, "CQ TEST SP9ABC SP9ABC", 10.0))
            .chain(chars(2, "CQ TEST SP9ABC SP9ABC", 30.0))
            .chain(std::iter::once(status(60.0, &[1, 2])))
            .collect()
    }

    #[test]
    fn the_same_scene_gives_a_spot_while_live_and_none_without_it() {
        for (live, want) in [(false, 0), (true, 1)] {
            let mut app = app_with(if live { "live" } else { "notlive" }, Settings::default());
            app.extra.spots_enabled = true;
            app.extra.my_call = "SP0XXX".into();
            app.extra.spots_port = free_port();
            app.extra.rig_source = "manual".into();
            app.extra.rig_manual_hz = 7_010_000.0;
            settle(&mut app);
            let _c = login(app.spots.as_ref().unwrap().port());
            std::thread::sleep(std::time::Duration::from_millis(300));
            for e in scene_events() {
                app.feed_spots_with(&e, live);
            }
            let sent = (0..40)
                .find_map(|_| {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    let n = app.spots.as_ref().unwrap().stats().sent;
                    (n > 0).then_some(n)
                })
                .unwrap_or(0);
            assert_eq!(sent, want, "live = {live}");
        }
    }

    #[test]
    fn a_retune_in_the_middle_of_a_transmission_never_gives_a_spot_between_the_two_frequencies() {
        let a = state(7_010_000.0);
        let b = state(7_020_000.0);
        let (ma, mb) = (
            RfMap {
                state: &a,
                conv: &CONV,
            },
            RfMap {
                state: &b,
                conv: &CONV,
            },
        );
        let mut feed = SpotsFeed::new("SP0XXX", 0.0);
        let mut out = Vec::new();
        out.extend(feed.event(&status(10.0, &[1, 2]), Some(&ma), |_| false));
        // channel 1 starts on 7010, the operator turns the knob to 7020 in the middle of it
        for (i, e) in chars(1, "CQ TEST SP9ABC SP9ABC", 10.0).iter().enumerate() {
            out.extend(feed.event(e, Some(if i < 8 { &ma } else { &mb }), |_| false));
        }
        for e in chars(2, "CQ TEST SP9ABC SP9ABC", 30.0) {
            out.extend(feed.event(&e, Some(&mb), |_| false));
        }
        out.extend(feed.event(&status(60.0, &[1, 2]), Some(&mb), |_| false));
        // what was read before the knob turned is dropped; what follows is a spot at the new frequency, never at the mean of the two
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].contains("7020.1"), "{out:?}");
    }

    #[test]
    fn a_new_capture_starts_the_feed_over_with_its_own_clock() {
        let st = state(7_010_000.0);
        let map = RfMap {
            state: &st,
            conv: &CONV,
        };
        let mut feed = SpotsFeed::new("SP0XXX", 1_000.0);
        // the first capture: one reading of the call
        for e in std::iter::once(status(10.0, &[1]))
            .chain(chars(1, "CQ TEST SP9ABC SP9ABC", 10.0))
            .chain(std::iter::once(status(30.0, &[1])))
        {
            assert!(feed.event(&e, Some(&map), |_| false).is_empty());
        }
        // a second capture begins (stream time 0 again, 2 h later): the reading before does not count as a second one
        feed.reset(1_000.0 + 7_200.0);
        for e in std::iter::once(status(0.5, &[1]))
            .chain(chars(1, "CQ TEST SP9ABC SP9ABC", 1.0))
            .chain(std::iter::once(status(30.0, &[1])))
        {
            assert!(feed.event(&e, Some(&map), |_| false).is_empty(), "{e:?}");
        }
    }

    #[test]
    fn typing_a_callsign_restarts_the_server_once_after_it_settles() {
        let port = free_port();
        let mut app = app_with("debounce", Settings::default());
        app.extra.spots_enabled = true;
        app.extra.spots_port = port;
        let t0 = std::time::Instant::now();
        for (i, prefix) in ["SP9", "SP9A", "SP9AB"].iter().enumerate() {
            app.extra.my_call = (*prefix).into();
            let waiting = app.sync_spots_at(t0 + std::time::Duration::from_millis(100 * i as u64));
            assert!(
                waiting && app.spots.is_none(),
                "{prefix}: nothing starts while it is typed"
            );
        }
        assert!(!app.sync_spots_at(t0 + std::time::Duration::from_millis(200) + RESTART_AFTER));
        assert!(app.spots.is_some());
        // switching off needs no waiting
        app.extra.spots_enabled = false;
        assert!(!app.sync_spots_at(t0 + std::time::Duration::from_secs(10)));
        assert!(app.spots.is_none());
    }

    #[test]
    fn the_operators_own_callsign_is_no_spot_even_with_a_portable_suffix() {
        let st = state(7_010_000.0);
        let map = RfMap {
            state: &st,
            conv: &CONV,
        };
        for own in ["SP9ABC", "SP9ABC/P", "DL/SP9ABC"] {
            let mut feed = SpotsFeed::new(own, 0.0);
            assert!(scene(&mut feed, Some(&map), |_| false).is_empty(), "{own}");
        }
        // another station is still a spot
        let mut feed = SpotsFeed::new("SP0XXX", 0.0);
        assert_eq!(scene(&mut feed, Some(&map), |_| false).len(), 1);
    }

    #[test]
    fn an_rtty_run_gives_no_spots() {
        let mut app = app_with("rtty", Settings::default());
        app.extra.spots_enabled = true;
        app.extra.my_call = "SP0XXX".into();
        app.extra.spots_port = free_port();
        app.extra.rig_source = "manual".into();
        app.extra.rig_manual_hz = 7_010_000.0;
        app.extra.rtty_enabled = true;
        settle(&mut app);
        let _c = login(app.spots.as_ref().unwrap().port());
        std::thread::sleep(std::time::Duration::from_millis(300));
        for e in scene_events() {
            app.feed_spots_with(&e, true);
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(app.spots.as_ref().unwrap().stats().sent, 0);
    }

    /// The number of lines the server has sent, waiting up to two seconds for the first.
    fn sent(app: &crate::app::CwApp) -> u64 {
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            let n = app.spots.as_ref().unwrap().stats().sent;
            if n > 0 {
                return n;
            }
        }
        0
    }

    /// T67.19: the stations of the Demo send callsigns, but they are not on the air. The same events and readings give a spot when a device is
    /// what is received, and none with the Demo, in the receiver mode and in the band mode.
    #[test]
    fn the_stations_of_the_demo_give_no_spots() {
        for (what, band, device) in [
            ("receiver-demo", false, ""),
            ("receiver-device", false, "a receiver"),
            ("band-demo", true, ""),
            ("band-device", true, "a receiver"),
        ] {
            // (a log of the session would be a file in the Documents folder of the person)
            let mut s = Settings {
                session_log: false,
                ..Settings::default()
            };
            s.sdr.use_sdr = true;
            s.spots_enabled = true;
            s.my_call = "SP0XXX".into();
            s.spots_port = free_port();
            let mut app = app_with(what, s);
            if band {
                app.extra.sdr.mode = crate::sdr::MODE_BAND.into();
                app.model = Some(
                    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("../..")
                        .join(cw_iq::trackdec::DEFAULT_MODEL_DIR),
                );
                app.start_band();
                app.wait_for_start();
                app.band.as_mut().expect("the band runs").name = device.into();
            } else {
                app.start();
                app.wait_for_start();
                app.sdr.as_mut().expect("the receiver runs").name = device.into();
            }
            assert_eq!(app.demo_receives(), device.is_empty(), "{what}");
            settle(&mut app);
            let state = app.spots_state();
            if device.is_empty() {
                // a sentence of its own: "(Start)" would say that nothing is received (T67.33b)
                let said = app.spots_status_text();
                assert_eq!(said.as_deref(), Some(crate::strings::s().spots_demo));
                let short = app.spots_bar_text();
                assert_eq!(short.as_deref(), Some(crate::strings::s().spots_bar_demo));
                assert_eq!(app.spots_colour(), Some(app.theme.warn));
            } else {
                assert!(matches!(state, Some(SpotsState::Running { .. })), "{what}");
            }
            let _c = login(app.spots.as_ref().unwrap().port());
            std::thread::sleep(std::time::Duration::from_millis(300));
            if let Some(run) = app.band.as_ref() {
                run.with_view(|v| {
                    let reading = |t: f64| cw_spots::Reading {
                        call: "SP9ABC".into(),
                        confidence: 0.95,
                        rf_hz: 7_048_000.0,
                        t_first: t,
                        t_last: t + 2.0,
                        snr_db: 20.0,
                        wpm: Some(25.0),
                        cq: true,
                        rtty: false,
                        gaps: false,
                        file: "x".into(),
                        file_id: "x".into(),
                        track: 1,
                    };
                    let now = v.now_unix;
                    v.readings = vec![reading(now - 40.0), reading(now - 20.0)];
                });
                app.feed_band_spots();
                assert!(
                    run_readings(&app).is_empty(),
                    "{what}: the readings are taken, so that they do not pile up"
                );
            } else {
                for e in scene_events() {
                    app.feed_spots(&e);
                }
            }
            assert_eq!(sent(&app) > 0, !device.is_empty(), "{what}");
            app.stop();
        }
    }

    /// The readings of the band that wait to be taken.
    fn run_readings(app: &crate::app::CwApp) -> Vec<cw_spots::Reading> {
        let run = app.band.as_ref().unwrap();
        run.with_view(|v| v.readings.clone()).unwrap_or_default()
    }
}
