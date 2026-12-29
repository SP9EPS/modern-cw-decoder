//! Data from N1MM Logger+ over UDP (FUNC2.3): a helper thread listens on this computer only, and the window takes the last state of the
//! radio, the counters and the logged contacts from a shared place. The packets are untrusted (`cw_lang::n1mm` reads them); they change what is shown and the
//! muting while transmitting, and never reach the radio, the serial port or N1MM: this socket only receives. The one command to N1MM, for a key of the
//! operator, is in `n1mm_tune.rs`.

use crate::cards::LoggedNote;
use cw_lang::n1mm::{parse_datagram, Contact, N1mmMessage, RadioInfo, MAX_DATAGRAM};
use cw_lang::qso::{Area, Areas};
use cw_lang::worked::{
    catalogue_id, is_contact_of, speaks_against, CardStation, ModeKind, WorkedLog,
};
use cw_rig::{RigClient, RigError, RigMode, RigState};
use std::collections::VecDeque;
use std::net::{Ipv4Addr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The port N1MM sends to unless told otherwise.
pub const DEFAULT_PORT: u16 = 12060;
/// The state of the radio is good for this long after its packet: N1MM sends one about every 10 s and at once after a change.
pub const RADIO_FRESH: Duration = Duration::from_secs(15);
/// The most datagrams read in one second; the rest is dropped and counted.
pub const MAX_PER_SECOND: u32 = 500;
/// The most contacts that wait for the window; the oldest goes first.
pub const MAX_WAITING: usize = 256;
/// The mark of a station worked already on this band, as hams write it in every language.
pub const WORKED_MARK: &str = "B4";
/// The longest name of a mode shown in the status bar.
const MODE_SHOWN: usize = 8;
/// The longest the thread waits for a datagram, so that it sees the end of the link soon.
const SLICE: Duration = Duration::from_millis(50);
/// The pause before a port that could not be opened is tried again.
pub const RETRY: Duration = Duration::from_secs(3);

/// What came from N1MM since the link started.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct N1mmStatus {
    /// The last state of the active radio and when it came.
    pub radio: Option<(RigState, Instant)>,
    /// The packet [`N1mmStatus::radio`] is from.
    pub info: Option<RadioInfo>,
    /// Datagrams read without an error.
    pub good: u64,
    /// Datagrams refused: damaged, too long, or over [`MAX_PER_SECOND`].
    pub refused: u64,
    /// When the last of the good ones came.
    pub good_at: Option<Instant>,
    /// When the last of the refused ones came.
    pub refused_at: Option<Instant>,
}

/// Whether `at` is no older than [`RADIO_FRESH`].
fn recent(at: Option<Instant>) -> bool {
    at.is_some_and(|t| t.elapsed() <= RADIO_FRESH)
}

impl N1mmStatus {
    /// What N1MM last said of the active radio, while that is good.
    pub fn fresh_info(&self) -> Option<&RadioInfo> {
        self.info
            .as_ref()
            .filter(|_| recent(self.radio.map(|r| r.1)))
    }

    /// Takes one datagram that came at `now`; a change of the log is handed back.
    fn take(&mut self, datagram: &[u8], now: Instant) -> Option<N1mmMessage> {
        match parse_datagram(datagram) {
            Ok(m) => {
                self.good += 1;
                self.good_at = Some(now);
                match m {
                    // the packet of the other radio does not say what the active one does
                    N1mmMessage::Radio(r) if r.radio_nr == r.active_radio_nr => {
                        self.radio = Some((state_of(&r), now));
                        self.info = Some(r);
                    }
                    N1mmMessage::Contact(_) | N1mmMessage::Replace(_) | N1mmMessage::Delete(_) => {
                        return Some(m)
                    }
                    _ => {}
                }
            }
            Err(_) => {
                // a state of the radio that cannot be read (a band we do not know, say) ends the one before it: "transmitting" must not stay
                if datagram.windows(11).any(|w| w == b"<RadioInfo>") {
                    self.radio = None;
                    self.info = None;
                }
                self.refuse(now);
            }
        }
        None
    }

    /// Counts one datagram that was not read.
    fn refuse(&mut self, now: Instant) {
        self.refused += 1;
        self.refused_at = Some(now);
    }
}

/// The state of the radio as the other ways to it give it.
fn state_of(r: &RadioInfo) -> RigState {
    RigState {
        freq_hz: r.freq_hz,
        mode: match r.mode.to_ascii_uppercase().as_str() {
            "CW" => RigMode::Cw,
            "CWR" | "CW-R" => RigMode::CwR,
            "USB" => RigMode::Usb,
            "LSB" => RigMode::Lsb,
            _ => RigMode::Other,
        },
        ptt: Some(r.is_transmitting),
    }
}

/// Lets [`MAX_PER_SECOND`] datagrams through in each second.
struct Limit {
    since: Instant,
    n: u32,
}

impl Limit {
    fn allows(&mut self, now: Instant) -> bool {
        if now.duration_since(self.since) >= Duration::from_secs(1) {
            (self.since, self.n) = (now, 0);
        }
        self.n = self.n.saturating_add(1);
        self.n <= MAX_PER_SECOND
    }
}

/// Why the link could not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartError {
    /// Another program has the port (or the system keeps it back): another one can work.
    pub in_use: bool,
    /// The text of the system.
    pub text: String,
}

/// The thread that listens to N1MM. Dropping it closes the socket.
pub struct N1mmLink {
    shared: Arc<Mutex<N1mmStatus>>,
    /// The changes of the log the window has not taken yet, at most [`MAX_WAITING`].
    waiting: Arc<Mutex<VecDeque<N1mmMessage>>>,
    quit: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl N1mmLink {
    /// Listens on `127.0.0.1:port`; nothing outside this computer can reach the socket.
    pub fn start(port: u16) -> Result<Self, StartError> {
        let open = || {
            let s = UdpSocket::bind((Ipv4Addr::LOCALHOST, port))?;
            s.set_read_timeout(Some(SLICE))?;
            Ok(s)
        };
        let socket = open().map_err(|e: std::io::Error| StartError {
            // Windows answers "access denied" for a port another program holds for itself or the system keeps back
            in_use: matches!(
                e.kind(),
                std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied
            ),
            text: e.to_string(),
        })?;
        let shared = Arc::new(Mutex::new(N1mmStatus::default()));
        let quit = Arc::new(AtomicBool::new(false));
        let waiting = Arc::new(Mutex::new(VecDeque::new()));
        let (s2, w2, q2) = (shared.clone(), waiting.clone(), quit.clone());
        let thread = std::thread::spawn(move || {
            // one byte more than allowed, so that a longer datagram is seen as too long and not cut to size
            let mut buf = vec![0u8; MAX_DATAGRAM + 1];
            let mut limit = Limit {
                since: Instant::now(),
                n: 0,
            };
            while !q2.load(Ordering::Relaxed) {
                let got = socket.recv(&mut buf);
                let now = Instant::now();
                let datagram = match &got {
                    Ok(n) => buf.get(..*n),
                    Err(e) => {
                        use std::io::ErrorKind::{Interrupted, TimedOut, WouldBlock};
                        if matches!(e.kind(), TimedOut | WouldBlock | Interrupted) {
                            continue;
                        }
                        // Windows reports a datagram longer than the buffer as an error; the pause is for one that repeats
                        std::thread::sleep(Duration::from_millis(1));
                        None
                    }
                };
                let allowed = limit.allows(now);
                let mut logged = None;
                if let Ok(mut s) = s2.lock() {
                    match datagram.filter(|_| allowed) {
                        Some(d) => logged = s.take(d, now),
                        None => s.refuse(now),
                    }
                }
                if let (Some(m), Ok(mut w)) = (logged, w2.lock()) {
                    wait_in(&mut w, m);
                }
            }
        });
        Ok(Self {
            shared,
            waiting,
            quit,
            thread: Some(thread),
        })
    }

    /// What has come so far.
    pub fn status(&self) -> N1mmStatus {
        self.shared.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// The changes of the log since the last call, in order.
    pub fn take_log(&self) -> VecDeque<N1mmMessage> {
        let waiting = self.waiting.lock();
        waiting
            .map(|mut w| std::mem::take(&mut *w))
            .unwrap_or_default()
    }

    /// The radio number `radio_nr` as N1MM reports it, for the link to the radio.
    pub fn client(&self, radio_nr: u8) -> N1mmClient {
        N1mmClient {
            radio_nr,
            shared: self.shared.clone(),
            tune_port: crate::n1mm_tune::port(),
        }
    }
}

/// Puts a change of the log at the end of the ones that wait.
fn wait_in(waiting: &mut VecDeque<N1mmMessage>, m: N1mmMessage) {
    if waiting.len() >= MAX_WAITING {
        waiting.pop_front();
    }
    waiting.push_back(m);
}

/// The callsign and the contest are set from N1MM at most this often each: a new contest starts the decoder over, so packets must not do it in a row.
const FOLLOW_EVERY: Duration = Duration::from_secs(10);

/// The heading of the exchange card tells what the second opinion has against a contact for this long, stream seconds (T67.22).
const DOUBT_SHOWN_S: f64 = 60.0;

/// What the second opinion has against a contact that is in the log (T67.22).
#[derive(Clone, Debug, PartialEq)]
struct Doubt {
    /// The identifier of the contact.
    id: String,
    /// The callsign in the log, and the one that the second opinion reads.
    call: String,
    read: String,
    /// The stream time when it was logged, and when the heading began to tell it: the second opinion can come a minute after the log.
    at: f64,
    told: f64,
}

/// What the window keeps of the log of N1MM (FUNC2.4).
#[derive(Clone, Debug, Default)]
pub struct N1mmLog {
    /// The stations worked.
    pub worked: WorkedLog,
    /// The contact that closed the exchange card last: its identifier, the callsign and the time (Unix seconds).
    closed: Option<(String, String, i64)>,
    /// The contact that the second opinion speaks against; the heading of the card tells it for [`DOUBT_SHOWN_S`].
    doubt: Option<Doubt>,
    /// When the callsign and the contest were last set from N1MM.
    set_call: Option<Instant>,
    set_contest: Option<Instant>,
    /// The stream time of the last contact logged on this computer.
    pub last_t: Option<f64>,
}

impl Drop for N1mmLink {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Relaxed);
        // one SLICE (Windows may make it longer; to be measured, FUNC2.10): the port must be free when the setting is turned on again
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The radio as N1MM reports it, and the way to ask N1MM to tune it.
pub struct N1mmClient {
    /// The radio this client is for; when another one is active it has no reading and sends nothing.
    radio_nr: u8,
    shared: Arc<Mutex<N1mmStatus>>,
    /// The port N1MM takes the command on.
    tune_port: u16,
}

impl RigClient for N1mmClient {
    fn poll(&mut self) -> Result<RigState, RigError> {
        let radio = self.shared.lock().ok().and_then(|s| {
            let same = s.info.as_ref().is_some_and(|i| i.radio_nr == self.radio_nr);
            s.radio.filter(|_| same)
        });
        // the window keeps the last reading for STALE_AFTER_S more, so that both together are RADIO_FRESH
        let limit = RADIO_FRESH - Duration::from_secs_f64(crate::rig::STALE_AFTER_S);
        radio
            .filter(|(_, at)| at.elapsed() <= limit)
            .map(|(state, _)| state)
            .ok_or(RigError::Timeout)
    }

    /// Asks N1MM to set the radio of this client (FUNC2.7), when it is still the active one. Only the link to the radio calls this, for a request of the operator.
    fn set_freq(&mut self, hz: f64) -> Result<(), RigError> {
        let status = self.shared.lock().map(|s| s.clone()).unwrap_or_default();
        let info = status
            .fresh_info()
            .filter(|i| i.radio_nr == self.radio_nr)
            .ok_or(RigError::Timeout)?;
        if info.is_transmitting {
            return Err(RigError::Protocol("transmitting".into()));
        }
        if info.is_connected == Some(false) {
            return Err(RigError::Io("N1MM has no radio".into()));
        }
        crate::n1mm_tune::send_frequency(self.tune_port, info.radio_nr, hz)
    }
}

impl crate::app::CwApp {
    /// Keeps the listener as the settings say: a socket while "Data from N1MM" is on, none otherwise. A port that could not be opened is tried
    /// again every [`RETRY`]. Once per frame, before the link to the radio.
    pub(crate) fn sync_n1mm(&mut self) {
        let want = self.extra.n1mm_enabled.then_some(self.extra.n1mm_port);
        if want.is_none() && self.n1mm_for.is_some() {
            // without the data everything is as if they never came
            self.n1mm_log = N1mmLog::default();
            self.state.exch.reopen_all_logged();
        }
        let retry = self
            .n1mm_error
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() >= RETRY);
        if want == self.n1mm_for && !retry {
            return;
        }
        self.n1mm_for = want;
        // the old socket is closed first: the new one can be on the same port
        self.n1mm = None;
        self.n1mm_error = None;
        match want.map(N1mmLink::start) {
            Some(Ok(l)) => self.n1mm = Some(l),
            Some(Err(e)) => self.n1mm_error = Some((e, Instant::now())),
            None => {}
        }
    }

    /// Uses what N1MM says besides the state of the radio (FUNC2.4): the own callsign and the contest, and the contacts of its log. Once per
    /// frame, and while the window is hidden.
    pub(crate) fn follow_n1mm(&mut self) {
        let Some(link) = &self.n1mm else { return };
        let (status, log) = (link.status(), link.take_log());
        let now = self.state.stream_time_s;
        // a new session counts its time from 0
        self.n1mm_log.last_t = self.n1mm_log.last_t.filter(|t| *t <= now);
        if !self.extra.n1mm_close {
            self.state.exch.reopen_all_logged();
            self.n1mm_log.doubt = None;
        }
        let info = status.fresh_info();
        for m in log {
            if let Some(session) = &mut self.session {
                match &m {
                    N1mmMessage::Contact(c) | N1mmMessage::Replace(c) => session.contact(now, c),
                    N1mmMessage::Delete(d) => session.contact_deleted(now, &d.id),
                    _ => {}
                }
            }
            match m {
                N1mmMessage::Contact(c) => {
                    self.n1mm_log.worked.add(&c);
                    if c.is_original {
                        self.n1mm_log.last_t = Some(self.state.stream_time_s);
                    }
                    self.close_logged_cards(&c, info);
                }
                N1mmMessage::Replace(c) => {
                    self.n1mm_log.worked.replace(&c);
                    self.state.exch.reopen_logged(&c.id, Some(&c.call));
                    // a correction of another value leaves the callsign in doubt
                    let corrected = |d: &mut Doubt| d.id == c.id && d.call != c.call;
                    self.n1mm_log.doubt.take_if(corrected);
                    self.close_logged_cards(&c, info);
                }
                N1mmMessage::Delete(d) => {
                    self.n1mm_log.worked.delete(&d);
                    self.state.exch.reopen_logged(&d.id, None);
                    self.n1mm_log.doubt.take_if(|x| x.id == d.id);
                }
                _ => {}
            }
        }
        self.follow_doubt();
        if !self.extra.n1mm_follow {
            return;
        }
        // a field that is being typed in is not overwritten under the fingers
        let call = info.and_then(|i| i.my_call.clone());
        let call = call.filter(|c| *c != self.extra.n1mm_seen_call);
        let rested = |t: Option<Instant>| t.is_none_or(|t| t.elapsed() >= FOLLOW_EVERY);
        let free = self.my_call_edit.is_none() && rested(self.n1mm_log.set_call);
        if let Some(c) = call.filter(|_| free) {
            if c != self.extra.my_call {
                self.save_my_call(&c);
                self.n1mm_log.set_call = Some(Instant::now());
            }
            self.extra.n1mm_seen_call = c;
        }
        let contest = self.n1mm_log.worked.contest().map(str::to_string);
        let area = self.extra.workspace_kind() == crate::workspace::Workspace::Contest;
        // the catalogue is read in the first frames
        let ready = area && !self.contest_entries.is_empty() && rested(self.n1mm_log.set_contest);
        let contest = contest.filter(|c| ready && *c != self.extra.n1mm_seen_contest);
        if let Some(contest) = contest {
            let id = catalogue_id(&contest);
            if let Some(id) = id.filter(|id| self.contest_entries.iter().any(|e| e.id == *id)) {
                if self.extra.contest_id != id {
                    self.extra.contest_id = id.into();
                    self.n1mm_log.set_contest = Some(Instant::now());
                }
            }
            self.extra.n1mm_seen_contest = contest;
        }
    }

    /// The operator set the own callsign: what N1MM says now is not newer than that.
    pub(crate) fn n1mm_call_set_by_hand(&mut self) {
        let status = self.n1mm.as_ref().map(N1mmLink::status);
        let info = status.as_ref().and_then(N1mmStatus::fresh_info);
        if let Some(c) = info.and_then(|i| i.my_call.clone()) {
            self.extra.n1mm_seen_call = c;
        }
    }

    /// Keeps what the second opinion has against the contact logged last that it speaks against (T67.22). It comes after the transmission: the contact can be in
    /// the log by then, and the next station on the card.
    fn follow_doubt(&mut self) {
        let now = self.state.stream_time_s;
        let own = self.extra.my_call.trim().to_uppercase();
        let book = self.scp_book.as_deref();
        let readings: Vec<_> = self.state.exch.logged_readings().collect();
        let doubts = readings.iter().filter_map(|r| {
            let read = r
                .read
                .filter(|c| *c != own && speaks_against(r.call, c, book))?;
            let known = self.n1mm_log.doubt.as_ref().filter(|d| d.id == r.id);
            Some(Doubt {
                id: r.id.into(),
                call: r.call.into(),
                read: read.into(),
                at: r.at,
                told: known.map_or(now, |d| d.told),
            })
        });
        let doubts: Vec<Doubt> = doubts.collect();
        // the one before stays also when another contact has closed its card; it goes when the text was read once more and has the logged callsign
        let stays = |d: &Doubt| {
            doubts.iter().any(|x| x.id == d.id) || !readings.iter().any(|r| r.id == d.id)
        };
        let before = self.n1mm_log.doubt.clone().filter(stays);
        self.n1mm_log.doubt = before
            .into_iter()
            .chain(doubts)
            // a new session counts its time from 0
            .filter(|d| d.at <= now)
            .max_by(|a, b| a.at.total_cmp(&b.at));
    }

    /// The frequency of the radio for the log: read now, or as N1MM gives it; `None` when neither is known.
    fn log_hz(&self, info: Option<&RadioInfo>) -> Option<f64> {
        self.rig_reading()
            .filter(|r| !r.typed && !r.stale())
            .map(|r| r.state.freq_hz)
            .or(info.map(|i| i.freq_hz))
    }

    /// Closes the exchange cards whose station is the one of the contact `c` (T16.7).
    fn close_logged_cards(&mut self, c: &Contact, info: Option<&RadioInfo>) {
        let live = self.live_source() && self.worker.is_some();
        let radio = info.is_none_or(|i| i.active_radio_nr == c.radio_nr);
        if !self.extra.n1mm_close || !live || !radio || !c.is_original {
            return;
        }
        let (Some(hz), Some(now)) = (self.log_hz(info), crate::app::system_unix_s()) else {
            return;
        };
        let t = self.state.stream_time_s - (now - c.unix_s as f64);
        let mut close = Vec::new();
        let areas = self.state.exch.areas(None);
        close.push((None, self.place_on_card(c, t, None, &areas, hz)));
        // a typed frequency can be an old one
        let read = self.rig_reading().is_some_and(|r| !r.typed);
        for card in self.state.exch.channel_cards(None) {
            let hz = self.tone_rf(card.hz).filter(|_| read).unwrap_or(hz);
            let channel = Some(card.channel);
            close.push((channel, self.place_on_card(c, t, channel, &card.areas, hz)));
        }
        for (channel, place) in close {
            let Some(place) = place else { continue };
            self.state.exch.close_logged(channel, &c.id, &c.call, place);
            if channel.is_none() {
                self.n1mm_log.closed = Some((c.id.clone(), c.call.clone(), c.unix_s));
            }
        }
    }

    /// Where the station of the contact `c`, saved at the stream time `t`, stands on the card of `channel` (`None`: the main card), which shows `areas` at
    /// `hz`: 0 is the place of the run station, 1 that of the caller. The operator may have logged the callsign that was sent, where the card shows one of the
    /// list and has read that one itself (T67.20), or the first reading that stands beside a callsign of the second opinion (T67.24); a place that shows the
    /// logged callsign comes before the others. The log may come late: a place that has the callsign only by the list does not count when a caller before was
    /// read with it, for then the contact is that one's.
    fn place_on_card(
        &mut self,
        c: &Contact,
        t: f64,
        channel: Option<u32>,
        areas: &Areas,
        hz: f64,
    ) -> Option<usize> {
        let last = |a: &Area| a.exchange.as_ref().map(|v| v.t_last);
        // a station that was only named by the other one is as fresh as that one's exchange
        let newest = [&areas.run, &areas.caller].into_iter().filter_map(last);
        let newest = newest.reduce(f64::max);
        let is = |areas: &Areas, i: usize, before: Option<&str>| {
            let area = [&areas.run, &areas.caller][i];
            let t_last = last(area).or(newest);
            let (Some(call), Some(t_last)) = (area.call.as_deref(), t_last) else {
                return false;
            };
            let card = CardStation {
                call,
                before,
                t_last,
                hz,
            };
            is_contact_of(c, t, &card)
        };
        let read = self.state.exch.read_on(channel, areas);
        let of_one_before = || {
            let before = self.state.exch.callers_before(channel);
            before.iter().any(|(call, t_last)| {
                let (before, t_last) = (None, *t_last);
                let card = CardStation {
                    call,
                    before,
                    t_last,
                    hz,
                };
                is_contact_of(c, t, &card)
            })
        };
        let shown = |i: &usize| is(areas, *i, None) && (read[*i].is_none() || !of_one_before());
        if let Some(i) = (0..2).find(shown) {
            return Some(i);
        }
        // the same card with the callsigns that it has read itself: the first readings are beside those
        let mut own = areas.clone();
        for (area, read) in [&mut own.run, &mut own.caller].into_iter().zip(read) {
            area.call = read.or(area.call.take());
        }
        let first = self.state.first_marks(&own, channel);
        // (its letters can stand apart: `G4 XYA`)
        let before = |i: usize| first[i].call.as_ref().map(|f| f.text.replace(' ', ""));
        (0..2)
            .find(|i| is(&own, *i, None))
            .or_else(|| (0..2).find(|i| is(&own, *i, before(*i).as_deref())))
    }

    /// When the station was worked on the band the radio is on, Unix seconds; `None` when it was not or the band is not known.
    pub(crate) fn worked_at(&self, call: &str, mode: ModeKind) -> Option<i64> {
        if self.n1mm_log.worked.is_empty() || call.contains('?') {
            return None;
        }
        let status = self.n1mm.as_ref().map(N1mmLink::status);
        let hz = self.log_hz(status.as_ref().and_then(N1mmStatus::fresh_info))?;
        self.n1mm_log.worked.worked_at(call, hz, mode)
    }

    /// The tooltip of the mark of a worked station, with the date when it was not today.
    pub(crate) fn worked_tip(unix_s: i64) -> String {
        let today = crate::app::system_unix_s().unwrap_or(0.0) as i64 / 86_400;
        let mut at = crate::transcript::utc_hms(unix_s as f64);
        if unix_s / 86_400 != today {
            let day = crate::replay_ui::film_date(u64::try_from(unix_s).unwrap_or(0));
            at = format!("{day} {at}");
        }
        crate::strings::fill(crate::strings::s().worked_tip, &[&at])
    }

    /// What the heading of the exchange card says of the log: what the second opinion has against a contact (T67.22), or, while the card is empty because its
    /// contact was logged, the callsign of that one.
    pub(crate) fn logged_note(&self) -> Option<LoggedNote> {
        use crate::strings::{fill, s as txt};
        let told = |d: &&Doubt| self.state.stream_time_s - d.told < DOUBT_SHOWN_S;
        if let Some(d) = self.n1mm_log.doubt.as_ref().filter(told) {
            let (call, read) = (&d.call, &d.read);
            let says = fill(txt().logged_second, &[read]);
            return Some(LoggedNote {
                texts: vec![
                    format!("\u{2713} {call} \u{b7} {says}"),
                    format!("\u{2713} {call} \u{2260} {read}?"),
                    format!("\u{2260} {read}?"),
                    "\u{2260}".into(),
                ],
                tip: fill(txt().logged_second_tip, &[call, read]),
                doubt: true,
            });
        }
        let (id, call, at) = self.n1mm_log.closed.as_ref()?;
        let shown = self.state.exch.closed_by_log() == Some(id.as_str());
        shown.then(|| LoggedNote {
            texts: vec![format!("\u{2713} {call}")],
            tip: Self::worked_tip(*at),
            doubt: false,
        })
    }

    /// The kind of mode that is received now.
    pub(crate) fn mode_kind(&self) -> ModeKind {
        if self.effective_rtty().is_some() {
            ModeKind::Rtty
        } else {
            ModeKind::Cw
        }
    }

    /// The channels of the stations of the Radar that were worked.
    pub(crate) fn worked_rows(&self, rows: &[cw_lang::radar::RadarRow]) -> Vec<u32> {
        let worked = |r: &cw_lang::radar::RadarRow| {
            let kind = match r.mode {
                cw_lang::radar::RadarMode::Cw => ModeKind::Cw,
                cw_lang::radar::RadarMode::Rtty => ModeKind::Rtty,
            };
            let call = r.call.as_ref().filter(|c| !c.uncertain)?;
            self.worked_at(&call.text, kind)
        };
        rows.iter()
            .filter(|r| worked(r).is_some())
            .map(|r| r.channel)
            .collect()
    }

    /// Whether N1MM says it transmits, for the gate of T40.9 when the radio is read another way.
    pub(crate) fn n1mm_transmits(&self) -> bool {
        self.extra.rig_source != "n1mm"
            && self
                .n1mm
                .as_ref()
                .is_some_and(|l| l.status().fresh_info().is_some_and(|i| i.is_transmitting))
    }

    /// Whether the radio is read from N1MM and N1MM says it has no link to it: a tuning would change a number in N1MM and not the radio.
    pub(crate) fn n1mm_without_radio(&self) -> bool {
        let status = self.n1mm.as_ref().map(N1mmLink::status);
        let info = status.as_ref().and_then(N1mmStatus::fresh_info);
        self.extra.rig_source == "n1mm" && info.is_some_and(|i| i.is_connected == Some(false))
    }

    /// What the link to the radio is made for: the port and the active radio (0 before the first packet). A packet that cannot be read changes nothing.
    pub(crate) fn n1mm_radio_key(&self) -> String {
        let port = format!("n1mm {} ", self.extra.n1mm_port);
        let info = self.n1mm.as_ref().and_then(|l| l.status().info);
        match (info, &self.rig_for) {
            (Some(i), _) => format!("{port}{}", i.radio_nr),
            (None, Some(k)) if k.starts_with(&port) => k.clone(),
            _ => format!("{port}0"),
        }
    }

    /// Whether `state` is what a packet that came after `at` says of the radio.
    pub(crate) fn n1mm_said_after(&self, at: Instant, state: &RigState) -> bool {
        let radio = self.n1mm.as_ref().and_then(|l| l.status().radio);
        radio.is_some_and(|r| r.1 > at && r.0 == *state)
    }

    /// What the bar says of the radio only N1MM knows: the name of the mode, and the frequency it transmits on while it works split.
    pub(crate) fn n1mm_radio_words(&self) -> (Option<String>, Option<f64>) {
        let status = self.n1mm.as_ref().map(N1mmLink::status);
        let Some(i) = status.as_ref().and_then(N1mmStatus::fresh_info) else {
            return (None, None);
        };
        (
            Some(i.mode.chars().take(MODE_SHOWN).collect()),
            i.is_split.then_some(i.tx_freq_hz),
        )
    }

    /// What the settings say of the log of N1MM, and that it has no link to the radio.
    pub(crate) fn n1mm_log_texts(&self) -> (Option<String>, Option<&'static str>) {
        use crate::strings::{fill, s as txt};
        let w = &self.n1mm_log.worked;
        let log = w
            .contest()
            .map(|c| fill(txt().n1mm_log, &[c, &w.len().to_string()]));
        let status = self.n1mm.as_ref().map(N1mmLink::status);
        let info = status.as_ref().and_then(N1mmStatus::fresh_info);
        let alone = info.is_some_and(|i| i.is_connected == Some(false));
        // `DX` is the general log, not a contest
        let foreign = |c: &str| c != "DX" && catalogue_id(c).is_none();
        let log = log.map(|l| match w.contest() {
            Some(c) if self.extra.n1mm_follow && foreign(c) => {
                format!("{l}\n{}", txt().n1mm_contest_unknown)
            }
            _ => l,
        });
        (log, alone.then_some(txt().n1mm_no_rig))
    }

    /// What the listener does, for the settings, and whether it is a warning; `None` with the setting off.
    pub(crate) fn n1mm_status_text(&self) -> Option<(String, bool)> {
        use crate::strings::{fill, s as txt};
        if !self.extra.n1mm_enabled {
            return None;
        }
        let port = self.extra.n1mm_port.to_string();
        if let Some((e, _)) = &self.n1mm_error {
            let text = if e.in_use {
                fill(txt().n1mm_busy, &[&port])
            } else {
                fill(txt().n1mm_failed, &[&port, &e.text])
            };
            return Some((text, true));
        }
        let s = self.n1mm.as_ref()?.status();
        let refused = s.refused.to_string();
        Some(if recent(s.radio.map(|r| r.1)) {
            let good = s.good.to_string();
            (fill(txt().n1mm_ok, &[&good, &refused]), false)
        } else if recent(s.good_at) {
            (txt().n1mm_no_radio.to_string(), true)
        } else if recent(s.refused_at) {
            (fill(txt().n1mm_unreadable, &[&refused]), true)
        } else {
            (fill(txt().n1mm_waiting, &[&port]), true)
        })
    }

    /// The counters for the status bar, only for a short time after a datagram was refused, and not when the bar says it already.
    pub(crate) fn n1mm_bar_text(&self) -> Option<String> {
        if !recent(self.n1mm.as_ref()?.status().refused_at) {
            return None;
        }
        let (text, _) = self.n1mm_status_text()?;
        (!self.rig_status_text().contains(&text)).then_some(text)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::settings::Settings;

    pub(crate) fn packet(freq: &str, tx: &str, radio: &str) -> String {
        format!(
            "<?xml version=\"1.0\"?>\n<RadioInfo><RadioNr>{radio}</RadioNr><Freq>{freq}</Freq><TXFreq>{freq}</TXFreq><Mode>CW</Mode>\
             <IsRunning>True</IsRunning><ActiveRadioNr>1</ActiveRadioNr><IsSplit>False</IsSplit><IsTransmitting>{tx}</IsTransmitting>\
             </RadioInfo>"
        )
    }

    pub(crate) fn free_port() -> u16 {
        let s = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        s.local_addr().unwrap().port()
    }

    pub(crate) fn send(port: u16, data: &[u8]) {
        let s = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        s.send_to(data, ("127.0.0.1", port)).unwrap();
    }

    fn wait(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !ok() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn app(dir: &str) -> crate::app::CwApp {
        let d = cw_testkit::temp_dir().join(format!("cw-app-n1mm-{}-{dir}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        crate::app::CwApp::with_settings(Settings::default(), d.join("settings.json"))
    }

    #[test]
    fn a_packet_becomes_the_state_of_the_radio_and_bad_ones_are_counted() {
        let port = free_port();
        let link = N1mmLink::start(port).unwrap();
        let mut client = link.client(1);
        assert_eq!(client.poll(), Err(RigError::Timeout), "nothing has come");
        send(port, packet("1402800", "True", "1").as_bytes());
        wait("the packet", || client.poll().is_ok());
        let st = client.poll().unwrap();
        assert!((st.freq_hz - 14_028_000.0).abs() < 1e-6);
        assert_eq!((st.mode, st.ptt), (RigMode::Cw, Some(true)));
        // damaged, too long, empty: counted, the state stays
        send(port, b"<contactinfo><call>");
        send(port, &vec![b' '; MAX_DATAGRAM + 100]);
        send(port, b"");
        wait("three refused", || link.status().refused == 3);
        // the other radio changes nothing, and neither does a packet of another kind
        send(port, packet("700500", "False", "2").as_bytes());
        send(port, b"<AppInfo></AppInfo>");
        wait("three read", || link.status().good == 3);
        assert_eq!(client.poll(), Ok(st));
        assert!(client.set_freq(7_000_000.0).is_err());
        // a state of the radio that cannot be read (2 m) ends the one before it: "transmitting" does not stay
        send(port, packet("14430000", "False", "1").as_bytes());
        wait("no state", || client.poll().is_err());
    }

    /// The recording of a real N1MM through the socket: every datagram is read and the state of the radio is that of its last packet.
    #[test]
    fn the_recording_of_n1mm_goes_through_the_socket() {
        let port = free_port();
        let link = N1mmLink::start(port).unwrap();
        let lines = include_str!("../../../testdata/n1mm-udp/n1mm-1.0.11118-dx.jsonl");
        let mut last = None;
        for (i, l) in lines.lines().enumerate() {
            let v: serde_json::Value = serde_json::from_str(l).unwrap();
            let data = unbase64(v["b64"].as_str().unwrap());
            if let Ok(N1mmMessage::Radio(r)) = parse_datagram(&data) {
                last = Some(state_of(&r));
            }
            send(port, &data);
            wait("the datagram", || link.status().good == i as u64 + 1);
        }
        assert_eq!(link.status().refused, 0);
        assert!(last.is_some());
        assert_eq!(link.client(1).poll().ok(), last);
    }

    fn unbase64(s: &str) -> Vec<u8> {
        const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
        for c in s.bytes().filter(|c| *c != b'=') {
            acc = (acc << 6 | ABC.iter().position(|a| *a == c).unwrap() as u32) & 0xffff;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits & 0xff) as u8);
            }
        }
        out
    }

    #[test]
    fn an_old_state_of_the_radio_is_no_state() {
        let old = Instant::now().checked_sub(RADIO_FRESH + Duration::from_secs(1));
        let mut s = N1mmStatus::default();
        s.take(packet("1402800", "True", "1").as_bytes(), old.unwrap());
        let mut c = N1mmClient {
            shared: Arc::new(Mutex::new(s)),
            tune_port: 0,
            radio_nr: 1,
        };
        assert_eq!(c.poll(), Err(RigError::Timeout));
    }

    #[test]
    fn a_flood_is_cut_to_the_limit_of_each_second() {
        let t0 = Instant::now();
        let mut l = Limit { since: t0, n: 0 };
        let let_in = |l: &mut Limit, t| (0..2000).filter(|_| l.allows(t)).count();
        assert_eq!(let_in(&mut l, t0), MAX_PER_SECOND as usize);
        assert_eq!(let_in(&mut l, t0 + Duration::from_millis(999)), 0);
        let next = t0 + Duration::from_secs(1);
        assert_eq!(let_in(&mut l, next), MAX_PER_SECOND as usize);
    }

    #[test]
    fn the_listener_is_off_by_default_and_its_port_is_free_again_after_it() {
        let mut a = app("off");
        assert!(!a.extra.n1mm_enabled);
        a.extra.n1mm_port = free_port();
        let bind = |a: &crate::app::CwApp| UdpSocket::bind(("127.0.0.1", a.extra.n1mm_port));
        a.sync_n1mm();
        assert!(a.n1mm.is_none() && a.n1mm_status_text().is_none());
        assert!(bind(&a).is_ok(), "no socket with the setting off");
        for _ in 0..3 {
            a.extra.n1mm_enabled = true;
            a.sync_n1mm();
            assert!(a.n1mm.is_some() && bind(&a).is_err());
            a.extra.n1mm_enabled = false;
            a.sync_n1mm();
            assert!(bind(&a).is_ok(), "the socket is closed at once");
        }
    }

    #[test]
    fn a_port_in_use_is_a_message_and_is_tried_again_by_itself() {
        let taken = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        let mut a = app("busy");
        a.extra.n1mm_enabled = true;
        a.extra.n1mm_port = taken.local_addr().unwrap().port();
        a.sync_n1mm();
        assert!(a.n1mm.is_none() && a.n1mm_error.as_ref().unwrap().0.in_use);
        let (text, bad) = a.n1mm_status_text().unwrap();
        assert!(bad && text.contains(&a.extra.n1mm_port.to_string()));
        drop(taken);
        a.sync_n1mm();
        assert!(a.n1mm.is_none(), "not in every frame");
        a.n1mm_error.as_mut().unwrap().1 = Instant::now().checked_sub(RETRY).unwrap();
        a.sync_n1mm();
        assert!(a.n1mm.is_some() && a.n1mm_error.is_none());
    }

    /// The four states of the link are told apart, and the counters come to the bar only after a refusal.
    #[test]
    fn the_status_says_what_is_missing() {
        let t = crate::strings::s();
        let mut a = app("status");
        a.extra.n1mm_enabled = true;
        a.extra.n1mm_port = free_port();
        a.sync_n1mm();
        let port = a.extra.n1mm_port;
        let start = |w: &str| w.split('{').next().unwrap().to_string();
        let is = |a: &crate::app::CwApp, w: &str| {
            a.n1mm_status_text()
                .is_some_and(|x| x.0.starts_with(&start(w)))
        };
        assert!(is(&a, t.n1mm_waiting));
        send(port, b"junk");
        wait("unreadable", || is(&a, t.n1mm_unreadable));
        send(port, b"<AppInfo></AppInfo>");
        wait("no radio", || is(&a, t.n1mm_no_radio));
        send(port, packet("1402800", "False", "1").as_bytes());
        wait("good", || a.n1mm_status_text().is_some_and(|x| !x.1));
        assert_eq!(a.n1mm_bar_text(), a.n1mm_status_text().map(|x| x.0));
        let link = a.n1mm.as_ref().unwrap();
        link.shared.lock().unwrap().refused_at =
            Instant::now().checked_sub(RADIO_FRESH + Duration::from_secs(1));
        assert_eq!(a.n1mm_bar_text(), None, "an old refusal is no news");
    }

    /// Makes the last packet of the radio older than its limit.
    fn age(a: &crate::app::CwApp) {
        let link = a.n1mm.as_ref().unwrap();
        let old = Instant::now().checked_sub(RADIO_FRESH + Duration::from_secs(1));
        let mut s = link.shared.lock().unwrap();
        s.radio.as_mut().unwrap().1 = old.unwrap();
        s.good_at = old;
    }

    /// The frequency, the mode and the transmit state get to where those of `rigctld` do; the radio is not tuned while it transmits; when N1MM
    /// goes silent the reading becomes stale and nothing says "transmitting" any more.
    #[test]
    fn n1mm_is_a_source_of_the_radio() {
        let t = crate::strings::s();
        let mut a = app("source");
        a.extra.n1mm_port = free_port();
        a.extra.n1mm_enabled = true;
        a.extra.rig_source = "n1mm".into();
        a.test_live = true;
        let ctx = egui::Context::default();
        a.sync_rig(&ctx);
        assert_eq!(a.radio_reading(), None);
        assert_eq!(a.rig_status_text(), a.n1mm_status_text().unwrap().0);
        assert_eq!(a.n1mm_bar_text(), None, "said once");
        send(a.extra.n1mm_port, packet("1402800", "True", "1").as_bytes());
        wait("the reading", || {
            a.sync_rig(&ctx);
            a.radio_reading().is_some()
        });
        let r = a.radio_reading().unwrap();
        assert!(!r.typed && !r.stale());
        assert!((r.state.freq_hz - 14_028_000.0).abs() < 1e-6);
        assert!(crate::rig::operator_transmits(true, Some(r)));
        assert!(a.rig_status_text().contains(t.rig_status_tx));
        for (on, why) in [(false, t.rig_refuse_off), (true, t.rig_refuse_tx)] {
            a.extra.rig_tune = on;
            a.rig_tune_here(700.0);
            assert!(a.rig_pending.is_none(), "nothing is asked of the radio");
            assert_eq!(a.rig_note.take().unwrap().0, why);
        }
        age(&a);
        wait("stale", || a.radio_reading().is_some_and(|r| r.stale()));
        assert!(!crate::rig::operator_transmits(true, a.rig_reading()));
        let text = a.rig_status_text();
        assert!(!text.contains(t.rig_status_tx), "{text}");
        assert!(text.contains(&a.n1mm_status_text().unwrap().0), "{text}");
        a.extra.rig_source = "off".into();
        a.sync_rig(&ctx);
        assert_eq!(a.radio_reading(), None);
    }

    /// A stand-in for N1MM: the socket it takes the command on. Clients made after this in the same thread send there.
    pub(crate) fn stand_in() -> UdpSocket {
        let s = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        s.set_read_timeout(Some(Duration::from_millis(300)))
            .unwrap();
        let port = s.local_addr().unwrap().port();
        crate::n1mm_tune::TEST_PORT.with(|p| p.set(port));
        s
    }

    pub(crate) fn heard(s: &UdpSocket) -> Option<String> {
        let mut buf = [0; 2048];
        let n = s.recv(&mut buf).ok()?;
        Some(String::from_utf8(buf[..n].to_vec()).unwrap())
    }

    /// The operator's action is one datagram to N1MM; the next packet of N1MM confirms it. Without one the operator is told, and packets, frames and
    /// time send nothing.
    #[test]
    fn a_tuning_through_n1mm_is_one_command_and_its_next_packet_confirms_it() {
        let t = crate::strings::s();
        let n1mm = stand_in();
        let mut a = app("tune");
        a.extra.n1mm_port = free_port();
        a.extra.n1mm_enabled = true;
        a.extra.rig_source = "n1mm".into();
        a.extra.rig_tune = true;
        a.test_live = true;
        let ctx = egui::Context::default();
        let reading = |a: &mut crate::app::CwApp, hz: f64| {
            wait("the reading", || {
                a.sync_rig(&ctx);
                let r = a.radio_reading();
                r.is_some_and(|r| (r.state.freq_hz - hz).abs() < 1.0)
            });
        };
        a.sync_rig(&ctx);
        send(
            a.extra.n1mm_port,
            packet("1402800", "False", "1").as_bytes(),
        );
        reading(&mut a, 14_028_000.0);
        assert_eq!(heard(&n1mm), None, "nothing without the operator");
        // 204 Hz above the pitch
        a.rig_tune_here(a.extra.rig_pitch_hz + 204.0);
        assert!(a.rig_pending.is_some());
        let c = heard(&n1mm).unwrap();
        assert!(c.contains("<frequency>14028.20</frequency>"), "{c}");
        assert!(c.contains("<radionr>1<") && c.contains(">Left<"), "{c}");
        send(
            a.extra.n1mm_port,
            packet("1402820", "False", "1").as_bytes(),
        );
        wait("the confirmation", || {
            a.sync_rig(&ctx);
            a.rig_pending.is_none()
        });
        assert_eq!(a.rig_note, None);
        assert_eq!(heard(&n1mm), None, "one command");
        // N1MM does not move the radio
        a.rig_tune_here(a.extra.rig_pitch_hz + 300.0);
        assert!(heard(&n1mm).is_some());
        for _ in 0..3 {
            send(
                a.extra.n1mm_port,
                packet("1402820", "False", "1").as_bytes(),
            );
        }
        wait("the failure", || {
            a.sync_rig(&ctx);
            a.rig_pending.is_none()
        });
        let note = a.rig_note.take().unwrap().0;
        assert_eq!(note, t.rig_tune_n1mm);
        assert_eq!(heard(&n1mm), None, "it is not sent again");
        // the packet comes late: until then the old frequency is not one to tune from, and then it is taken as the move it was
        std::thread::sleep(crate::rig::TUNE_SPACING);
        a.sync_rig(&ctx);
        assert!(a.rig_doubt.is_some());
        a.rig_tune_here(a.extra.rig_pitch_hz + 300.0);
        assert!(a.rig_pending.is_none());
        assert_eq!(a.rig_note.take().unwrap().0, t.rig_refuse_stale);
        a.doubt_jump = true;
        send(
            a.extra.n1mm_port,
            packet("1403500", "False", "1").as_bytes(),
        );
        wait("the late packet", || {
            a.sync_rig(&ctx);
            a.rig_doubt.is_none()
        });
        assert_eq!(a.home.map(|h| h.hz), Some(14_028_200.0));
        // the other radio is another radio: what waited is over, there is no way back to where the first one stood
        reading(&mut a, 14_035_000.0);
        a.rig_tune_here(a.extra.rig_pitch_hz + 300.0);
        assert!(a.rig_pending.is_some() && heard(&n1mm).is_some());
        let second = packet("702000", "False", "2").replace(
            "<ActiveRadioNr>1</ActiveRadioNr>",
            "<ActiveRadioNr>2</ActiveRadioNr>",
        );
        send(a.extra.n1mm_port, second.as_bytes());
        reading(&mut a, 7_020_000.0);
        assert!(a.rig_pending.is_none() && a.home.is_none());
        assert_eq!(a.rig_note.take().unwrap().0, t.rig_n1mm_changed);
        a.rig_asked = None;
        a.rig_tune_here(a.extra.rig_pitch_hz + 100.0);
        let c = heard(&n1mm).unwrap();
        assert!(c.contains("<radionr>2<") && c.contains(">Right<"), "{c}");
        send(
            a.extra.n1mm_port,
            second.replace("702000", "702010").as_bytes(),
        );
        wait("the second radio", || {
            a.sync_rig(&ctx);
            a.rig_pending.is_none()
        });
        // N1MM without a radio
        a.rig_asked = None;
        let alone = packet("1402820", "False", "1").replace(
            "</RadioInfo>",
            "<IsConnected>False</IsConnected></RadioInfo>",
        );
        send(a.extra.n1mm_port, alone.as_bytes());
        wait("no radio", || a.n1mm_without_radio());
        a.rig_tune_here(a.extra.rig_pitch_hz + 300.0);
        assert!(a.rig_pending.is_none());
        assert_eq!(a.rig_note.take().unwrap().0, t.rig_refuse_n1mm_radio);
        assert!(a.n1mm.as_ref().unwrap().client(1).set_freq(14e6).is_err());
        assert_eq!(heard(&n1mm), None);
    }

    /// A radio that started to transmit after the window looked is not tuned, nor one N1MM has said nothing of for a while.
    #[test]
    fn the_client_looks_again_before_the_command() {
        let n1mm = stand_in();
        let link = N1mmLink::start(free_port()).unwrap();
        let mut client = link.client(1);
        assert!(client.set_freq(14e6).is_err(), "no radio yet");
        let give = |tx: &str, at: Instant| {
            let mut s = link.shared.lock().unwrap();
            s.take(packet("1402800", tx, "1").as_bytes(), at);
        };
        give("True", Instant::now());
        assert_eq!(client.poll().unwrap().ptt, Some(true));
        assert!(client.set_freq(14e6).is_err());
        // another radio is active now
        let mut other = link.client(2);
        assert!(other.poll().is_err());
        let old = Instant::now().checked_sub(RADIO_FRESH + Duration::from_secs(1));
        give("False", old.unwrap());
        assert!(client.poll().is_err() && client.set_freq(14e6).is_err());
        assert_eq!(heard(&n1mm), None);
        give("False", Instant::now());
        assert!(other.set_freq(14e6).is_err());
        assert_eq!(heard(&n1mm), None);
        client.set_freq(14e6).unwrap();
        assert!(heard(&n1mm).is_some());
    }

    /// With the window hidden no frame is drawn; the end of the transmission must still open the gate.
    #[test]
    fn the_transmit_gate_opens_while_the_window_is_hidden() {
        let mut a = app("hidden");
        a.extra.n1mm_port = free_port();
        a.extra.n1mm_enabled = true;
        a.extra.rig_source = "n1mm".into();
        a.test_live = true;
        let wav = cw_testkit::temp_dir().join(format!("cw-app-n1mm-{}.wav", std::process::id()));
        cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 8000 * 4], 8000).unwrap();
        a.wav_path = wav.to_str().unwrap().into();
        a.start_file();
        a.wait_for_engine();
        assert!(a.worker.is_some());
        a.test_live = true;
        let ctx = egui::Context::default();
        a.sync_rig(&ctx);
        for tx in ["True", "False"] {
            send(a.extra.n1mm_port, packet("1402800", tx, "1").as_bytes());
            wait(tx, || {
                a.drain_while_hidden(&ctx);
                a.state.tx.transmitting() == (tx == "True")
            });
        }
        a.stop();
        std::fs::remove_file(&wav).ok();
    }

    /// The recording and a flood of junk reach the listener while the text of the decoder goes to a stand-in for the serial port: not a byte
    /// is written there, and no tuning is asked for.
    #[cfg(unix)]
    #[test]
    fn packets_write_nothing_to_the_serial_port() {
        let mut a = app("tnc");
        let d = cw_testkit::temp_dir().join(format!("cw-app-n1mm-tnc-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let fifo = cw_testkit::FifoCapture::new(d.join("port"));
        let name = d.join("port").to_str().unwrap().to_string();
        wait("the port", || {
            a.tnc.sync(Some(&name));
            a.tnc.is_open()
        });
        a.extra.n1mm_port = free_port();
        a.extra.n1mm_enabled = true;
        a.extra.rig_source = "n1mm".into();
        a.extra.rig_tune = true;
        let ctx = egui::Context::default();
        a.sync_rig(&ctx);
        for i in 0..50 {
            let tx = if i % 2 == 0 { "True" } else { "False" };
            send(a.extra.n1mm_port, packet("1402800", tx, "1").as_bytes());
            send(a.extra.n1mm_port, b"<Spot><dxcall>SP9XYZ</dxcall></Spot>");
            a.sync_rig(&ctx);
            a.drain_events();
        }
        wait("the packets", || {
            a.sync_rig(&ctx);
            a.n1mm.as_ref().unwrap().status().good >= 50
        });
        assert!(a.rig_pending.is_none());
        a.tnc.disconnect();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(fifo.finish(), b"", "the port took text");
        std::fs::remove_dir_all(&d).ok();
    }

    /// A change of the log as N1MM writes it.
    fn logged(kind: &str, id: &str, call: &str, freq: &str, more: &str) -> String {
        format!(
            "<{kind}><contestname>CQWWCW</contestname><timestamp>2026-12-23 18:00:40</timestamp><rxfreq>{freq}</rxfreq><mode>CW</mode>\
             <call>{call}</call><radionr>1</radionr><ID>{id}</ID>{more}</{kind}>"
        )
    }

    /// 2026-12-23 18:00:45 UTC.
    const NOW: f64 = 1_798_048_845.0;

    /// An app that listens to N1MM and receives live: N1MM is on 14 028 kHz, and the card shows an exchange of G3XYZ that has just ended.
    fn app_with_card(dir: &str) -> crate::app::CwApp {
        let mut a = app(dir);
        a.extra.n1mm_port = free_port();
        a.extra.n1mm_enabled = true;
        a.extra.rig_source = "n1mm".into();
        let wav = a.settings_path.with_extension("wav");
        std::fs::create_dir_all(wav.parent().unwrap()).unwrap();
        cw_sim::wav::write_wav_i16(&wav, &vec![0.0; 8000 * 4], 8000).unwrap();
        a.wav_path = wav.to_str().unwrap().into();
        a.start_file();
        a.wait_for_engine();
        assert!(a.worker.is_some());
        a.test_live = true;
        crate::app::TEST_NOW.with(|t| t.set(Some(NOW)));
        for (t0, text) in [(0.0, "CQ TEST DL1ABC DL1ABC TEST"), (20.0, "G3XYZ 5NN 14")] {
            let toks = cw_core::token::encode(text).unwrap();
            let toks = toks.into_iter().chain([cw_core::token::SPACE]);
            for (i, t) in toks.enumerate() {
                let c = cw_core::decoder::DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9);
                a.state.exch.push(0, &c);
            }
            a.state.exch.tick(t0 + 8.0);
        }
        a.state.stream_time_s = 28.0;
        say(&mut a, &packet("1402800", "False", "1"));
        a
    }

    /// Sends one packet and lets the window take it.
    fn say(a: &mut crate::app::CwApp, data: &str) {
        let before = a.n1mm.as_ref().map_or(0, |l| l.status().good);
        a.sync_rig(&egui::Context::default());
        send(a.extra.n1mm_port, data.as_bytes());
        wait("the packet", || {
            a.n1mm.as_ref().unwrap().status().good > before
        });
        // the change of the log is handed over just after the counter
        std::thread::sleep(Duration::from_millis(20));
        a.follow_n1mm();
    }

    fn card_open(a: &crate::app::CwApp) -> bool {
        a.state.exch.areas(None) != cw_lang::qso::Areas::default()
    }

    /// The card hears an exchange that waits for the second opinion; the stream goes on for 7 s.
    fn hear(a: &mut crate::app::CwApp, t0: f64, text: &str) -> Vec<cw_core::decoder::DecodedChar> {
        let tokens = cw_core::token::encode(text).unwrap().into_iter();
        let tokens = tokens.chain([cw_core::token::SPACE]).enumerate();
        let ch = |(i, t)| cw_core::decoder::DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9);
        let chars: Vec<_> = tokens.map(ch).collect();
        for c in &chars {
            a.state.first.push(0, c);
            a.state.exch.hear(0, c, true);
        }
        at(a, t0 + 7.0);
        chars
    }

    /// The second opinion says `text` instead, letter by letter.
    fn judge(a: &mut crate::app::CwApp, raw: &[cw_core::decoder::DecodedChar], text: &str) {
        let tokens = cw_core::token::encode(text).unwrap().into_iter();
        let tokens = tokens.chain([cw_core::token::SPACE]).zip(raw);
        let ch = |(t, c): (u8, &cw_core::decoder::DecodedChar)| {
            cw_core::decoder::DecodedChar::new(t, c.time_s, 1.0)
        };
        let chars: Vec<_> = tokens.map(ch).collect();
        let end = chars.last().unwrap().time_s;
        a.state.first.final_text(0, end + 0.5, &chars);
        a.state.exch.final_text(0, end + 0.5, &chars, &[]);
        let now = a.state.stream_time_s;
        at(a, now);
    }

    /// The stream is at `t`, and a frame is drawn. The recording began 28 s before [`NOW`].
    fn at(a: &mut crate::app::CwApp, t: f64) {
        a.state.stream_time_s = t;
        a.state.exch.tick(t);
        crate::app::TEST_NOW.with(|x| x.set(Some(NOW - 28.0 + t)));
        a.follow_n1mm();
    }

    /// T67.22: the second opinion comes when the contact is in the log already and has another callsign: the heading of the card says so for a minute, also
    /// with the next station on the card, until the contact is corrected or deleted. T67.24: so it is when the second opinion was there before and the contact
    /// is logged with what the card showed until then.
    #[test]
    fn the_second_opinion_speaks_against_a_contact_that_is_in_the_log() {
        let texts = |a: &crate::app::CwApp| a.logged_note().map(|n| (n.doubt, n.texts));
        let logged_at = |kind: &str, call: &str| {
            let p = logged(kind, "21", call, "1402800", "");
            p.replace("18:00:40", "18:01:02")
        };
        let worked = |call: &str| Some((false, vec![format!("\u{2713} {call}")]));
        let doubt = || {
            let says = crate::strings::fill(crate::strings::s().logged_second, &["G4XYZ"]);
            let long = format!("\u{2713} G4XYA \u{b7} {says}");
            let texts = [
                long.as_str(),
                "\u{2713} G4XYA \u{2260} G4XYZ?",
                "\u{2260} G4XYZ?",
                "\u{2260}",
            ];
            Some((true, texts.map(String::from).to_vec()))
        };
        let cases = [
            "contactreplace",
            "contactdelete",
            "zone",
            "switch",
            "restart",
            "time",
            "same",
            "book",
            "own",
        ];
        let orders = [false, true].map(|early| cases.map(|after| (early, after)));
        for (i, (early, after)) in orders.concat().into_iter().enumerate() {
            let mut a = app_with_card(&format!("doubt{i}"));
            let calls = ["DL1ABC", "G3XYZ", "G4XYZ", "F5ABC"].map(String::from);
            a.scp_book = Some(cw_lang::CallBook::from_calls(calls).into());
            if after == "book" {
                // the second opinion has a callsign that no one knows
                a.scp_book = Some(cw_lang::CallBook::from_calls(["G4XYA".to_string()]).into());
            }
            if after == "own" {
                a.extra.my_call = " g4xyz ".into();
            }
            let over = hear(&mut a, 40.0, "G4XYA 5NN 14");
            assert!(card_open(&a) && a.logged_note().is_none(), "{after}");
            let same = after == "same";
            let text = if same { "G4XYA 5NN 14" } else { "G4XYZ 5NN 14" };
            if early {
                judge(&mut a, &over, text);
                assert!(card_open(&a) && a.logged_note().is_none(), "{after}");
            }
            say(&mut a, &logged_at("contactinfo", "G4XYA"));
            assert!(!card_open(&a), "{after}: closed by the first reading");
            if !early {
                assert_eq!(texts(&a), worked("G4XYA"), "{after}");
                if after == "time" {
                    // it can come a minute after the log, when the station sends without a pause: the note has its whole minute all the same
                    at(&mut a, 57.0);
                }
                judge(&mut a, &over, text);
            }
            assert!(!card_open(&a), "{after}: it stays closed");
            if same || after == "book" || after == "own" {
                assert_eq!(texts(&a), worked("G4XYA"), "{after}");
                continue;
            }
            assert_eq!(texts(&a), doubt(), "{after}");
            let tip = a.logged_note().unwrap().tip;
            assert!(tip.contains("G4XYA") && tip.contains("G4XYZ"), "{tip}");
            match after {
                "contactreplace" => {
                    say(&mut a, &logged_at(after, "G4XYZ"));
                    assert!(!card_open(&a), "the card is the one of the contact again");
                    assert_eq!(texts(&a), worked("G4XYZ"));
                    let next = hear(&mut a, 60.0, "F5ABC 5NN 14");
                    judge(&mut a, &next, "F5ABC 5NN 14");
                    assert!(card_open(&a) && a.logged_note().is_none());
                }
                "contactdelete" => {
                    say(&mut a, &logged_at(after, "G4XYA"));
                    assert!(card_open(&a) && a.logged_note().is_none());
                }
                "zone" => {
                    // the callsign in the log is the same as before
                    say(&mut a, &logged_at("contactreplace", "G4XYA"));
                    assert!(!card_open(&a));
                    assert_eq!(texts(&a), doubt());
                }
                "switch" => {
                    a.extra.n1mm_close = false;
                    a.follow_n1mm();
                    assert!(card_open(&a) && a.logged_note().is_none());
                }
                "restart" => {
                    // the time of the stream begins at 0 again
                    a.state.stream_time_s = 3.0;
                    a.follow_n1mm();
                    assert_eq!(texts(&a), worked("G4XYA"));
                }
                _ => {
                    // the next station is on the card, and its contact goes into the log
                    let next = hear(&mut a, 60.0, "F5ABC 5NN 14");
                    judge(&mut a, &next, "F5ABC 5NN 14");
                    assert!(card_open(&a));
                    assert_eq!(texts(&a), doubt());
                    let p = logged("contactinfo", "22", "F5ABC", "1402800", "");
                    say(&mut a, &p.replace("18:00:40", "18:01:22"));
                    assert!(!card_open(&a));
                    assert_eq!(texts(&a), doubt(), "another contact closed its card");
                    // now only the note itself knows of the doubt: a correction of another value leaves it
                    say(&mut a, &logged_at("contactreplace", "G4XYA"));
                    assert_eq!(texts(&a), doubt(), "the zone was corrected");
                    let told = if early { 46.0 } else { 57.0 };
                    at(&mut a, told + 59.0);
                    assert_eq!(texts(&a), doubt());
                    at(&mut a, told + 61.0);
                    assert_eq!(texts(&a), worked("F5ABC"), "after a minute");
                }
            }
        }
    }

    /// T67.24: what stands beside a callsign on the card is the first reading of that place, not the station that was on the card before.
    #[test]
    fn a_late_contact_with_the_station_before_does_not_close_the_card_of_a_similar_one() {
        let mut a = app_with_card("before");
        let over = hear(&mut a, 40.0, "G4XYA 5NN 14");
        judge(&mut a, &over, "G4XYA 5NN 14");
        // the first reading has no callsign of the next station: only the second opinion puts it on the card
        let next = hear(&mut a, 60.0, "EEEEE 5NN 14");
        judge(&mut a, &next, "G4XYZ 5NN 14");
        let areas = a.state.exch.areas(None);
        assert_eq!(areas.caller.call.as_deref(), Some("G4XYZ"));
        let c = |id: &str, call: &str| {
            let p = logged("contactinfo", id, call, "1402800", "");
            p.replace("18:00:40", "18:01:22")
        };
        say(&mut a, &c("21", "G4XYA"));
        assert!(card_open(&a) && a.logged_note().is_none());
        say(&mut a, &c("22", "G4XYZ"));
        assert!(!card_open(&a));
    }

    /// T67.24: the first reading can have a gap inside of the callsign, the log has none.
    #[test]
    fn a_first_reading_with_a_gap_is_the_logged_callsign_too() {
        let mut a = app_with_card("gap");
        // the callsign that the card has before it is that of another time: the window has heard it too
        let earlier = hear(&mut a, 30.0, "F5ABC 5NN 14");
        judge(&mut a, &earlier, "F5ABC 5NN 14");
        let over = hear(&mut a, 40.0, "G4 XYA 5NN 14");
        let letters: Vec<_> = (over.iter().enumerate())
            .filter(|(i, _)| *i != 2)
            .map(|(_, c)| c.clone())
            .collect();
        judge(&mut a, &letters, "G4XYZ 5NN 14");
        let p = logged("contactinfo", "21", "G4XYA", "1402800", "");
        say(&mut a, &p.replace("18:00:40", "18:01:02"));
        assert!(!card_open(&a));
    }

    #[test]
    fn a_logged_contact_closes_its_card_and_no_other() {
        let mut a = app_with_card("close");
        assert!(card_open(&a));
        let c = |id: &str, call: &str, freq: &str, more: &str| {
            logged("contactinfo", id, call, freq, more)
        };
        for (what, p) in [
            ("another callsign", c("1", "G3XYA", "1402800", "")),
            ("another band", c("2", "G3XYZ", "702800", "")),
            ("another frequency", c("3", "G3XYZ", "1403000", "")),
            (
                "another radio",
                c("4", "G3XYZ", "1402800", "").replace("<radionr>1", "<radionr>2"),
            ),
            (
                "too late",
                c("5", "G3XYZ", "1402800", "").replace("18:00:40", "18:03:40"),
            ),
            (
                "too early",
                c("6", "G3XYZ", "1402800", "").replace("18:00:40", "17:59:40"),
            ),
            (
                "another computer",
                c("7", "G3XYZ", "1402800", "<IsOriginal>False</IsOriginal>"),
            ),
        ] {
            say(&mut a, &p);
            assert!(card_open(&a), "{what}");
        }
        say(&mut a, &c("8", "G3XYZ", "1402800", ""));
        assert!(!card_open(&a), "the contact of the card");
        assert_eq!(a.exchange_previous().len(), 1, "it is in the list");
        let note = a.logged_note().unwrap();
        assert_eq!(note.texts, ["\u{2713} G3XYZ"]);
        assert!(!note.doubt && !note.tip.is_empty());
        assert_eq!(a.n1mm_log.last_t, Some(28.0));
        // damaged: nothing changes
        send(a.extra.n1mm_port, b"<contactdelete><ID>8</ID>");
        wait("refused", || a.n1mm.as_ref().unwrap().status().refused == 1);
        a.follow_n1mm();
        assert!(!card_open(&a));
        // the callsign was corrected: the card was of another station
        say(
            &mut a,
            &logged("contactreplace", "8", "G3XYA", "1402800", ""),
        );
        assert!(card_open(&a));
        say(
            &mut a,
            &logged("contactreplace", "8", "G3XYZ", "1402800", ""),
        );
        assert!(!card_open(&a), "and back");
        say(
            &mut a,
            &logged("contactdelete", "8", "G3XYZ", "1402800", ""),
        );
        assert!(card_open(&a), "deleted");
        assert!(a.logged_note().is_none());
        // without closing, and without the data, a closed card is shown again
        say(&mut a, &c("11", "G3XYZ", "1402800", ""));
        assert!(!card_open(&a));
        a.extra.n1mm_close = false;
        a.follow_n1mm();
        assert!(card_open(&a));
        a.extra.n1mm_close = true;
        say(&mut a, &c("12", "G3XYZ", "1402800", ""));
        assert!(!card_open(&a));
        a.extra.n1mm_enabled = false;
        a.extra.rig_source = "off".into();
        a.sync_n1mm();
        assert!(card_open(&a));
        a.extra.n1mm_enabled = true;
        a.extra.rig_source = "n1mm".into();
        say(&mut a, &packet("1402800", "False", "1"));
        // only the mark
        a.extra.n1mm_close = false;
        say(&mut a, &c("9", "G3XYZ", "1402800", ""));
        assert!(card_open(&a) && a.worked_at("G3XYZ", ModeKind::Cw).is_some());
        a.extra.n1mm_close = true;
        // a file has a time of its own
        a.test_live = false;
        say(&mut a, &c("10", "G3XYZ", "1402800", ""));
        assert!(card_open(&a));
        // a new session counts its time from 0
        assert!(a.n1mm_log.last_t.is_some());
        a.state.stream_time_s = 1.0;
        a.follow_n1mm();
        assert!(a.n1mm_log.last_t.is_none());
        a.stop();
    }

    #[test]
    fn the_changes_of_the_log_are_in_the_session_log() {
        use cw_engine::eventlog::{read_log, LogRecord};
        let mut a = app_with_card("session-log");
        let dir = a.settings_path.with_extension("sessions");
        std::fs::remove_dir_all(&dir).ok();
        a.session = Some(
            crate::session::SessionLog::open(&dir, NOW - 28.0, 8000, "multi", "classic").unwrap(),
        );
        let path = a.session.as_ref().unwrap().path().to_path_buf();
        for (kind, call, more) in [
            ("contactinfo", "G3XYZ", ""),
            ("contactreplace", "G3XYA", ""),
            ("contactdelete", "G3XYA", ""),
            ("contactinfo", "DL1ABC", "<IsOriginal>False</IsOriginal>"),
        ] {
            say(&mut a, &logged(kind, "8", call, "1402800", more));
        }
        a.session = None;
        let file = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
        let got: Vec<_> = read_log(file)
            .unwrap()
            .into_iter()
            .filter(|r| {
                matches!(
                    r,
                    LogRecord::Contact { .. } | LogRecord::ContactDeleted { .. }
                )
            })
            .collect();
        let contact = |call: &str, original: bool| LogRecord::Contact {
            t: 28.0,
            id: "8".into(),
            unix_s: 1_798_048_840,
            call: call.into(),
            freq_hz: 14_028_000.0,
            mode: "CW".into(),
            original,
        };
        let deleted = LogRecord::ContactDeleted {
            t: 28.0,
            id: "8".into(),
        };
        let want = [
            contact("G3XYZ", true),
            contact("G3XYA", true),
            deleted,
            contact("DL1ABC", false),
        ];
        assert_eq!(got, want);
        a.stop();
        std::fs::remove_dir_all(&dir).ok();
    }

    /// T67.20: the operator logs the callsign that stands on the card, from the list, or the one that he heard, which the card had read.
    #[test]
    fn a_logged_contact_closes_the_card_by_the_callsign_of_the_list_and_by_that_of_the_card() {
        for (n, call, closes) in [(1, "G3ABZ", true), (2, "G3XYZ", true), (3, "G3ABC", false)] {
            let mut a = app_with_card(&format!("listed-{n}"));
            let book = cw_lang::CallBook::from_calls(["G3ABZ".to_string()]);
            a.state.exch.set_book(Some(std::sync::Arc::new(book)));
            a.state.exch.set_tone_calls(Vec::new(), true);
            let listed = cw_lang::CallCandidate {
                t_first: 15.0,
                t_last: 16.0,
                ..cw_lang::CallCandidate::named("G3ABZ", 0)
            };
            a.state.exch.candidate(&listed, false);
            let areas = a.state.exch.areas(None);
            assert_eq!(areas.caller.call.as_deref(), Some("G3ABZ"));
            say(&mut a, &logged("contactinfo", "1", call, "1402800", ""));
            assert_eq!(card_open(&a), !closes, "{call}");
            a.stop();
        }
    }

    /// T67.20: the log of a contact comes when the next caller, with a similar callsign that nobody knows, has the card already.
    #[test]
    fn a_late_log_does_not_close_the_card_of_the_next_caller_with_a_similar_callsign() {
        let listed = |a: &mut crate::app::CwApp, call: &str, t: f64| {
            let call = cw_lang::CallCandidate {
                id: u32::from(call == "DL1ABC"),
                t_first: 1.0,
                t_last: t,
                ..cw_lang::CallCandidate::named(call, 0)
            };
            a.state.exch.candidate(&call, false);
        };
        let start = |dir: &str| {
            let mut a = app_with_card(dir);
            let known = ["DL1ABC", "G3XYZ"].map(str::to_string);
            let book = cw_lang::CallBook::from_calls(known);
            a.state.exch.set_book(Some(std::sync::Arc::new(book)));
            a.state.exch.set_tone_calls(Vec::new(), true);
            listed(&mut a, "DL1ABC", 5.0);
            listed(&mut a, "G3XYZ", 21.0);
            a
        };
        let calls = |a: &crate::app::CwApp| {
            let areas = a.state.exch.areas(None);
            [areas.run.call, areas.caller.call].map(Option::unwrap_or_default)
        };
        // G3XYZ is worked, then G3XAB sends its exchange
        let mut a = start("late");
        hear(&mut a, 28.5, "5NN 15");
        hear(&mut a, 32.0, "TU DL1ABC TEST");
        hear(&mut a, 38.0, "G3XAB 5NN 14");
        hear(&mut a, 42.0, "5NN 15");
        assert_eq!(calls(&a), ["DL1ABC", "G3XYZ"]);
        let log = |s: i32| {
            let text = logged("contactinfo", "1", "G3XYZ", "1402800", "");
            let time = format!("18:{:02}:{:02}", s / 60, s % 60);
            text.replace("18:00:40", &time)
        };
        // (the stream time 30 s)
        say(&mut a, &log(47));
        assert!(card_open(&a), "the contact was the one before");
        a.stop();
        // much later it is the station that the card shows
        let mut a = start("again");
        hear(&mut a, 28.5, "5NN 15");
        hear(&mut a, 32.0, "TU DL1ABC TEST");
        listed(&mut a, "G3XYZ", 310.0);
        hear(&mut a, 311.0, "CQ TEST DL1ABC DL1ABC TEST");
        hear(&mut a, 320.0, "G3XAB 5NN 14");
        hear(&mut a, 324.0, "5NN 15");
        assert_eq!(a.state.exch.callers_before(None)[0].0, "G3XYZ");
        assert_eq!(calls(&a), ["DL1ABC", "G3XYZ"]);
        say(&mut a, &log(342));
        assert!(!card_open(&a), "worked again");
        a.stop();
        // the run station has sent its exchange to others before, with the callsign that is in the log
        let mut a = start("run");
        hear(&mut a, 30.0, "TU DL1ABC TEST");
        hear(&mut a, 38.0, "CQ TEST DL1AXC TEST");
        hear(&mut a, 46.0, "OK1XYZ 5NN 14");
        assert_eq!(calls(&a)[0], "DL1ABC");
        let log = log(66).replace("G3XYZ", "DL1ABC");
        say(&mut a, &log);
        assert!(!card_open(&a), "the run station");
        a.stop();
    }

    #[test]
    fn a_logged_contact_closes_the_card_of_its_channel_also_beside_a_typed_frequency() {
        for source in ["n1mm", "manual"] {
            let mut a = app_with_card(&format!("channels-{source}"));
            a.extra.rig_source = source.into();
            if source == "manual" {
                // typed long ago and forgotten
                a.extra.rig_manual_hz = 7_000_000.0;
            }
            a.state.exch.set_per_channel(true);
            for (ch, hz, call) in [(0, 600.0, "G3XYZ"), (1, 900.0, "F5ABC")] {
                a.state.exch.set_channel_freq(ch, hz);
                let cq = format!("CQ TEST {call} {call} TEST");
                for (t0, text) in [(10.0, cq.as_str()), (20.0, "OK1ABC 5NN 14")] {
                    let toks = cw_core::token::encode(text).unwrap();
                    let toks = toks.into_iter().chain([cw_core::token::SPACE]);
                    for (i, t) in toks.enumerate() {
                        let c = cw_core::decoder::DecodedChar::new(t, t0 + 0.1 * i as f64, 0.9);
                        a.state.exch.push(ch, &c);
                    }
                }
            }
            a.state.exch.tick(28.0);
            assert_eq!(a.state.exch.channel_cards(None).len(), 2);
            say(&mut a, &logged("contactinfo", "1", "G3XYZ", "1402800", ""));
            let cards = a.state.exch.channel_cards(None);
            let open = |ch: u32| {
                let card = cards.iter().find(|c| c.channel == ch);
                card.is_some_and(|c| c.areas != cw_lang::qso::Areas::default())
            };
            assert!(!open(0) && open(1), "{source}");
            a.stop();
        }
    }

    #[test]
    fn a_worked_station_is_marked_on_its_band_and_forgotten_with_the_setting() {
        let mut a = app_with_card("worked");
        say(&mut a, &logged("contactinfo", "1", "DL1ABC", "1402800", ""));
        assert!(a.worked_at("DL1ABC/P", ModeKind::Cw).is_some());
        assert!(a.worked_at("DL1ABC", ModeKind::Rtty).is_none());
        assert!(a.worked_at("DL1AB?", ModeKind::Cw).is_none());
        assert_eq!(
            a.n1mm_log_texts().0.map(|t| t.contains("CQWWCW")),
            Some(true)
        );
        say(&mut a, &packet("702800", "False", "1"));
        wait("the other band", || {
            a.sync_rig(&egui::Context::default());
            a.worked_at("DL1ABC", ModeKind::Cw).is_none()
        });
        a.extra.n1mm_enabled = false;
        a.extra.rig_source = "off".into();
        a.sync_rig(&egui::Context::default());
        assert!(a.n1mm_log.worked.is_empty() && a.n1mm_log.last_t.is_none());
        a.stop();
    }

    #[test]
    fn the_callsign_and_the_contest_follow_n1mm_when_it_gives_a_new_one() {
        let with_call = |c: &str| {
            packet("1402800", "False", "1")
                .replace("<RadioNr>", &format!("<mycall>{c}</mycall><RadioNr>"))
        };
        let mut a = app("follow");
        a.extra.n1mm_port = free_port();
        a.extra.n1mm_enabled = true;
        a.extra.my_call = "SP9OLD".into();
        a.switch_workspace(crate::workspace::Workspace::Contest);
        let text = include_str!("../../../contests/contests.json");
        a.contest_entries =
            cw_lang::contest::Catalogue::from_json(text, std::path::Path::new("../../contests"))
                .unwrap()
                .entries;
        say(&mut a, &with_call("K1TST"));
        assert_eq!(a.extra.my_call, "K1TST");
        a.save_my_call("K1TST/P");
        say(&mut a, &with_call("K1TST"));
        assert_eq!(
            a.extra.my_call, "K1TST/P",
            "the operator's own change stays"
        );
        a.my_call_edit = Some("K".into());
        say(&mut a, &with_call("K2TST"));
        assert_eq!(a.extra.my_call, "K1TST/P", "not while it is being typed");
        a.my_call_edit = None;
        a.follow_n1mm();
        assert_eq!(a.extra.my_call, "K1TST/P", "not one after another");
        a.n1mm_log.set_call = None;
        a.follow_n1mm();
        assert_eq!(a.extra.my_call, "K2TST");
        // the operator answers a new value with one of their own
        a.n1mm_log.set_call = None;
        a.my_call_edit = Some("K".into());
        say(&mut a, &with_call("K4TST"));
        a.my_call_edit = None;
        a.change(crate::settings_ui::Setting::MyCall("K2TST".into()));
        a.follow_n1mm();
        assert_eq!(a.extra.my_call, "K2TST");
        // off and on again, or a new start of the program: still not a new value
        a.extra.n1mm_enabled = false;
        a.sync_n1mm();
        a.extra.n1mm_enabled = true;
        say(&mut a, &with_call("K4TST"));
        assert_eq!(a.extra.my_call, "K2TST");

        say(&mut a, &logged("contactinfo", "1", "DL1ABC", "1402800", ""));
        assert_eq!(a.extra.contest_id, "cqww-cw");
        a.extra.contest_id = String::new();
        say(&mut a, &logged("contactinfo", "2", "DL2ABC", "1402800", ""));
        assert_eq!(a.extra.contest_id, "", "the operator's own change stays");
        let wpx = logged("contactinfo", "4", "DL3ABC", "1402800", "");
        say(&mut a, &wpx.replace("CQWWCW", "CQWPXCW"));
        assert_eq!(a.extra.contest_id, "", "not one after another");
        a.n1mm_log.set_contest = None;
        a.follow_n1mm();
        assert_eq!(a.extra.contest_id, "cqwpx-cw");
        a.extra.contest_id = String::new();
        a.n1mm_log.set_contest = None;
        let other = logged("contactinfo", "3", "DL3ABC", "1402800", "");
        say(&mut a, &other.replace("CQWWCW", "CWOPS"));
        assert_eq!(a.extra.contest_id, "", "not in the catalogue");
        let texts = a.n1mm_log_texts().0.unwrap();
        assert!(texts.contains(crate::strings::s().n1mm_contest_unknown));
        a.extra.n1mm_follow = false;
        say(&mut a, &with_call("K3TST"));
        say(&mut a, &other.replace("CQWWCW", "CQWPXCW"));
        assert_eq!(
            (a.extra.my_call.as_str(), a.extra.contest_id.as_str()),
            ("K2TST", "")
        );
    }

    /// The recording of a real N1MM through the window: the contacts that are in its log at the end are the worked ones.
    #[test]
    fn the_recording_gives_the_worked_stations() {
        let mut a = app("recording");
        a.extra.n1mm_port = free_port();
        a.extra.n1mm_enabled = true;
        a.sync_rig(&egui::Context::default());
        let mut log = WorkedLog::new();
        for l in include_str!("../../../testdata/n1mm-udp/n1mm-1.0.11118-dx.jsonl").lines() {
            let v: serde_json::Value = serde_json::from_str(l).unwrap();
            let data = unbase64(v["b64"].as_str().unwrap());
            match parse_datagram(&data).unwrap() {
                N1mmMessage::Contact(c) => log.add(&c),
                N1mmMessage::Replace(c) => log.replace(&c),
                N1mmMessage::Delete(d) => log.delete(&d),
                _ => {}
            }
            send(a.extra.n1mm_port, &data);
        }
        wait("the recording", || {
            a.follow_n1mm();
            a.n1mm.as_ref().unwrap().status().good >= 85
        });
        std::thread::sleep(Duration::from_millis(50));
        a.follow_n1mm();
        assert!(!log.is_empty());
        assert_eq!(
            (a.n1mm_log.worked.len(), a.n1mm_log.worked.contest()),
            (log.len(), Some("DX"))
        );
        assert_eq!(a.extra.my_call, "K1TST");
        let t = crate::strings::s();
        assert_eq!(
            a.n1mm_log_texts().1,
            Some(t.n1mm_no_rig),
            "IsConnected is False there"
        );
    }

    #[test]
    fn n1mm_mutes_beside_a_radio_read_another_way() {
        let mut a = app_with_card("gate");
        a.extra.rig_source = "manual".into();
        a.extra.rig_manual_hz = 14_028_000.0;
        for tx in [true, false] {
            say(
                &mut a,
                &packet("1402800", if tx { "True" } else { "False" }, "1"),
            );
            a.feed_tx_gate();
            assert_eq!(a.state.tx.transmitting(), tx);
        }
        say(&mut a, &packet("1402800", "True", "1"));
        a.feed_tx_gate();
        age(&a);
        a.feed_tx_gate();
        assert!(!a.state.tx.transmitting(), "N1MM has gone silent");
        a.stop();
    }

    #[test]
    fn the_bar_says_the_mode_and_the_split() {
        let mut a = app("split");
        a.extra.n1mm_port = free_port();
        a.extra.n1mm_enabled = true;
        a.extra.rig_source = "n1mm".into();
        let p = packet("1408000", "False", "1").replace("<Mode>CW", "<Mode>RTTY");
        say(&mut a, &p);
        wait("the mode", || {
            a.sync_rig(&egui::Context::default());
            a.rig_status_text().contains("RTTY")
        });
        assert!(!a.rig_status_text().contains("split"));
        let p = p.replace("<TXFreq>1408000", "<TXFreq>1408500");
        say(&mut a, &p.replace("<IsSplit>False", "<IsSplit>True"));
        assert!(a
            .rig_status_text()
            .ends_with(&format!("split {}", crate::rig::khz_text(14_085_000.0))));
    }

    #[test]
    fn the_contacts_that_wait_are_bounded() {
        let mut w = VecDeque::new();
        for i in 0..MAX_WAITING + 3 {
            let p = logged("contactinfo", &i.to_string(), "DL1ABC", "1402800", "");
            wait_in(&mut w, parse_datagram(p.as_bytes()).unwrap());
        }
        assert_eq!(w.len(), MAX_WAITING);
        assert!(matches!(w.front(), Some(N1mmMessage::Contact(c)) if c.id == "3"));
    }

    /// Nothing in this file can send: no packet, no text to the serial port.
    #[test]
    fn the_listener_has_no_way_out() {
        let src = include_str!("n1mm.rs");
        let code = src.split("#[cfg(test)]").next().unwrap();
        for out in [
            ".send(",
            ".send_to(",
            ".connect(",
            "tnc",
            "TextSink",
            "request_tune",
        ] {
            assert!(!code.contains(out), "{out}");
        }
    }
}
