//! TNC output for N1MM's CW Reader (T12.5, SPEC §14): the decoded text written to a serial
//! port. Called on the GUI thread, which receives the engine events, but it never waits for the port
//! (T12.6): the port is opened and written by a helper thread (`cw_engine::TncLink`). Never in the audio callback.

use crate::strings::{fill, s as txt};
use cw_engine::{EngineEvent, TncLink, TncNotice};

/// What the window says about the TNC port (T24.8a).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TncState {
    /// No port name: the output is off.
    Off,
    /// The operator pressed "Disconnect": the port stays closed until "Connect".
    Disconnected,
    /// The port is open.
    Connected(String),
    /// Opening failed (the port does not exist, access denied); the message is the engine's.
    Error(String),
    /// The port is not open for now because the other side (N1MM) takes no text: not opened yet, or
    /// closed again. Not an error: the decoding goes on and the port is retried by itself.
    WaitingForN1mm,
    /// A port is set and allowed, but closed for now (nothing is being decoded, or the mode is
    /// not the single-signal one).
    Waiting,
}

/// The state shown next to the port field. `error` is the last failure not yet cleared (the caller
/// clears it when the port answers again and when the port is not wanted).
///
/// `soft` says that the failure is of the kind "the other side takes no text" (see
/// [`TncOutput::soft_error`]): the state is then `WaitingForN1mm`, not an error.
pub fn tnc_state(
    port: &str,
    disconnected: bool,
    open: bool,
    error: Option<&str>,
    soft: bool,
) -> TncState {
    let port = port.trim();
    if port.is_empty() {
        TncState::Off
    } else if open {
        TncState::Connected(port.to_string())
    } else if disconnected {
        TncState::Disconnected
    } else if let Some(e) = error {
        if soft {
            TncState::WaitingForN1mm
        } else {
            TncState::Error(e.to_string())
        }
    } else {
        TncState::Waiting
    }
}

/// The TNC port the window writes to, opened and closed as the settings and the run change.
///
/// T12.6: nothing here waits for the port. Opening, writing and retrying run in the helper thread
/// of [`TncLink`]; a port whose other side is not open (N1MM not started yet) gives the message
/// "not answering" and starts working by itself when the other side appears.
#[derive(Default)]
pub struct TncOutput {
    /// The port that should be open now (`None` = off), as last given to [`TncOutput::sync`].
    wanted: Option<String>,
    /// The link to it; `None` while off.
    link: Option<TncLink>,
    /// The last failure was of the kind "the other side takes no text" (N1MM not open, or closed
    /// its end), not a failure of the port itself.
    soft: bool,
    /// The system's own text of that failure, for the hover.
    detail: Option<String>,
}

impl TncOutput {
    /// Makes the output match `wanted`: a changed port is given up (ending its line, without
    /// waiting) and the new one is opened in the background. Returns a message for the status bar
    /// when opening fails or does not answer; the open is retried by itself, with one message per
    /// outage.
    pub fn sync(&mut self, wanted: Option<&str>) -> Option<String> {
        let wanted = wanted.map(str::trim).filter(|w| !w.is_empty());
        if self.wanted.as_deref() != wanted {
            self.close();
            self.soft = false;
            self.detail = None;
            self.wanted = wanted.map(str::to_string);
            self.link = wanted.map(TncLink::new);
        }
        let notices = self.link.as_mut()?.poll();
        self.message(notices)
    }

    /// Whether a word goes to the port only when it is over (T44.43): the sound comes from a receiver, which can go away in the middle of a callsign.
    pub fn hold_words(&mut self, on: bool) {
        if let Some(link) = &mut self.link {
            link.hold_words(on);
        }
    }

    /// Passes one engine event to the port (`Char`, `ChannelClosed`; `Status` gives the stream
    /// time for the line end after a pause), without waiting. Returns a message when the port
    /// failed or does not answer.
    pub fn event(&mut self, ev: &EngineEvent) -> Option<String> {
        let notices = self.link.as_mut()?.event(ev);
        self.message(notices)
    }

    /// Closes the port and forgets the wanted name, so the next [`TncOutput::sync`] opens it again
    /// (the "open again" button after a failure). Returns a message, if any (none today: the close
    /// does not wait for the port, so it cannot fail).
    pub fn reopen(&mut self) -> Option<String> {
        self.soft = false;
        self.detail = None;
        self.wanted = None;
        self.close();
        None
    }

    /// Closes the port now and forgets it (the "Disconnect" button); nothing opens it again until
    /// the next [`TncOutput::sync`] with a name. Returns a message, if any (see [`TncOutput::reopen`]).
    pub fn disconnect(&mut self) -> Option<String> {
        self.sync(None)
    }

    /// Whether the last failure is "the other side (N1MM) takes no text" (not answering, the other
    /// side closed its end, an earlier connection still holds the port), as opposed to a port that
    /// cannot be opened. Such a failure is shown as waiting, not as an error.
    pub fn soft_error(&self) -> bool {
        self.soft
    }

    /// The system's own text of the last failure (for the hover), if any.
    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }

    /// Whether a port is open and takes text.
    pub fn is_open(&self) -> bool {
        self.link.as_ref().is_some_and(TncLink::is_open)
    }

    /// Bytes dropped so far because the port took none (queue full or not open). Today only the
    /// tests ask; the count is for a status line that does not exist yet.
    #[cfg(all(test, unix))]
    pub fn dropped_bytes(&self) -> u64 {
        self.link.as_ref().map_or(0, TncLink::dropped_bytes)
    }

    /// Like closing by `sync(None)`, then waits up to `timeout` for the helper thread to write what
    /// is queued (tests; the window never waits). Returns whether it finished.
    #[cfg(all(test, unix))]
    pub fn close_wait(&mut self, timeout: std::time::Duration) -> bool {
        self.wanted = None;
        match self.link.take() {
            Some(mut l) => l.close_and_wait(timeout),
            None => true,
        }
    }

    /// Ends the line and gives the port up; never waits.
    fn close(&mut self) {
        if let Some(mut l) = self.link.take() {
            l.close();
        }
    }

    fn message(&mut self, notices: Vec<TncNotice>) -> Option<String> {
        let name = self.wanted.clone().unwrap_or_default();
        let mut first = None;
        for n in notices {
            let (text, soft, detail) = match n {
                TncNotice::OpenFailed(e) => (
                    Some(fill(txt().tnc_open_error, &[&name, &e])),
                    false,
                    Some(e),
                ),
                // N1MM closed its end of the pair: the system's words ("Broken pipe") are only the detail
                TncNotice::WriteFailed(e) => {
                    (Some(fill(txt().tnc_write_error, &[&name])), true, Some(e))
                }
                TncNotice::NotAnswering => {
                    (Some(fill(txt().tnc_not_answering, &[&name])), true, None)
                }
                TncNotice::PreviousStillOpen => {
                    (Some(fill(txt().tnc_previous_busy, &[&name])), true, None)
                }
                // the port answers again: the caller clears the old message when `is_open` holds
                TncNotice::Recovered => (None, false, None),
            };
            if text.is_some() {
                self.soft = soft;
                self.detail = detail;
                first = first.or(text);
            } else {
                self.soft = false;
                self.detail = None;
            }
        }
        first
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use cw_core::decoder::DecodedChar;
    #[cfg(unix)]
    use cw_core::token::encode;
    use std::path::PathBuf;

    #[cfg(unix)]
    const WAIT: std::time::Duration = std::time::Duration::from_secs(5);

    fn dir(name: &str) -> PathBuf {
        let d = cw_testkit::temp_dir().join(format!("cw-app-tnc-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[cfg(unix)]
    fn ch(c: &str, t: f64) -> EngineEvent {
        EngineEvent::Char {
            channel: 0,
            ch: DecodedChar::new(encode(c).unwrap()[0], t, 1.0),
        }
    }

    #[cfg(unix)]
    fn status(t: f64) -> EngineEvent {
        EngineEvent::Status {
            stream_time_s: t,
            channels: Vec::new(),
            recording_s: None,
            input_peak_dbfs: -120.0,
        }
    }

    /// Calls `sync` until the port is open (it opens in the background); returns the messages.
    #[cfg(unix)]
    fn open_now(t: &mut TncOutput, name: &str) -> Vec<String> {
        let mut msgs: Vec<String> = t.sync(Some(name)).into_iter().collect();
        let t0 = std::time::Instant::now();
        while !t.is_open() && t0.elapsed() < std::time::Duration::from_secs(5) {
            msgs.extend(t.sync(Some(name)));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        msgs
    }

    /// Calls `sync` until the first message comes (the open runs in the background).
    fn first_message(t: &mut TncOutput, name: &str) -> Option<String> {
        let t0 = std::time::Instant::now();
        while t0.elapsed() < std::time::Duration::from_secs(5) {
            if let Some(m) = t.sync(Some(name)) {
                return Some(m);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        None
    }

    /// A named pipe stands in for the serial port (a plain file is refused).
    #[cfg(unix)]
    fn pipe(d: &std::path::Path, name: &str) -> cw_testkit::FifoCapture {
        cw_testkit::FifoCapture::new(d.join(name))
    }

    #[cfg(unix)]
    #[test]
    fn reopen_makes_the_next_sync_open_the_port_again() {
        let d = dir("reopen");
        let cap = pipe(&d, "com");
        let name = cap.name();
        let mut t = TncOutput::default();
        assert!(open_now(&mut t, name).is_empty());
        assert!(t.is_open());
        assert!(t.reopen().is_none());
        assert!(!t.is_open());
        assert!(open_now(&mut t, name).is_empty());
        assert!(t.is_open());
        cap.finish();
    }

    #[cfg(unix)]
    #[test]
    fn writes_the_same_bytes_as_the_cli() {
        let d = dir("bytes");
        let cap = pipe(&d, "com16");
        let mut t = TncOutput::default();
        assert!(open_now(&mut t, cap.name()).is_empty());
        assert!(t.is_open());
        for ev in [
            ch("C", 1.0),
            ch("Q", 1.1),
            status(2.0),
            ch("K", 2.5),
            status(6.0),
        ] {
            assert!(t.event(&ev).is_none());
        }
        // a pause of more than 3 s ended the line; stopping adds nothing
        assert!(t.close_wait(WAIT), "stop");
        assert!(!t.is_open());
        assert_eq!(cap.finish(), b"CQK\r\n");
        // the line open at the stop is ended by it
        let cap = pipe(&d, "com17");
        assert!(open_now(&mut t, cap.name()).is_empty());
        assert!(t.event(&ch("E", 7.0)).is_none());
        assert!(t.close_wait(WAIT), "stop");
        assert_eq!(cap.finish(), b"E\r\n");
        std::fs::remove_dir_all(&d).ok();
    }

    /// T44.43: with a receiver a word goes to the port when it is over, and one that a hole in the sound cut does not go at all.
    #[cfg(unix)]
    #[test]
    fn a_word_that_is_cut_does_not_go_out_when_words_are_held() {
        let d = dir("held");
        for (hold, want) in [(true, &b"K\r\n"[..]), (false, &b"QRK\r\n"[..])] {
            let cap = pipe(&d, if hold { "com18" } else { "com19" });
            let mut t = TncOutput::default();
            assert!(open_now(&mut t, cap.name()).is_empty());
            t.hold_words(hold);
            let cut = EngineEvent::WordCut {
                channel: 0,
                time_s: 1.1,
                start: false,
            };
            for ev in [ch("Q", 1.0), ch("R", 1.1), cut, ch("K", 1.5), status(6.0)] {
                assert!(t.event(&ev).is_none());
            }
            assert!(t.close_wait(WAIT), "stop");
            assert_eq!(cap.finish(), want, "{hold}");
        }
        std::fs::remove_dir_all(&d).ok();
    }

    /// A named pipe with NO reader: opening it for writing blocks (the other side, N1MM, is not
    /// open yet). T12.6: the window thread must not wait for it.
    #[cfg(unix)]
    #[test]
    fn a_port_without_a_reader_does_not_block_the_calling_thread() {
        let d = dir("noreader");
        let path = d.join("com15");
        assert!(std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success());
        let name = path.to_str().unwrap().to_string();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut t = TncOutput::default();
            t.sync(Some(&name));
            t.event(&ch("A", 0.0));
            t.event(&ch("B", 0.1));
            t.event(&status(5.0));
            let dropped = t.dropped_bytes();
            t.sync(None);
            tx.send(dropped).ok();
        });
        let dropped = rx.recv_timeout(std::time::Duration::from_secs(1));
        assert!(dropped.is_ok(), "the calling thread hung on the port");
        assert_eq!(
            dropped.unwrap_or(1),
            0,
            "text within the open limit waits for the open (the drop after the limit: tnc_link tests)"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_plain_file_is_refused_with_a_message_and_left_alone() {
        let d = dir("plainfile");
        let file = d.join("log.adi");
        std::fs::write(&file, b"precious data").unwrap();
        let mut t = TncOutput::default();
        let msg = first_message(&mut t, file.to_str().unwrap());
        assert!(msg.is_some_and(|m| m.contains("log.adi")));
        assert!(!t.is_open());
        assert_eq!(std::fs::read(&file).unwrap(), b"precious data");
        std::fs::remove_dir_all(&d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn an_empty_name_is_off_and_a_failed_port_gives_one_message_per_outage() {
        let mut t = TncOutput::default();
        assert!(t.sync(Some("  ")).is_none());
        assert!(!t.is_open());
        assert!(t.event(&ch("A", 0.0)).is_none(), "nothing to write to");
        let d = dir("fail");
        let bad = d.join("no/such/port");
        let bad = bad.to_str().unwrap();
        assert!(first_message(&mut t, bad).is_some_and(|e| e.contains("port TNC")));
        assert!(
            t.sync(Some(bad)).is_none(),
            "same name: one message for the outage, however often it is retried"
        );
        // a new name is tried again
        let good = pipe(&d, "p");
        assert!(open_now(&mut t, good.name()).is_empty());
        assert!(t.is_open());
        good.finish();
        std::fs::remove_dir_all(&d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn changing_the_port_ends_the_line_on_the_old_one() {
        let d = dir("change");
        let (a, b) = (pipe(&d, "a"), pipe(&d, "b"));
        let mut t = TncOutput::default();
        open_now(&mut t, a.name());
        t.event(&ch("A", 0.0));
        open_now(&mut t, b.name());
        t.event(&ch("B", 0.5));
        assert!(t.close_wait(WAIT));
        // the old port was given up without waiting: its helper writes the line end, then lets go
        assert!(cw_engine::tnc_link::wait_port_released(a.name(), WAIT));
        assert_eq!(a.finish(), b"A\r\n");
        assert_eq!(b.finish(), b"B\r\n");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn the_state_follows_the_port_the_button_and_the_error() {
        assert_eq!(tnc_state("  ", false, false, None, false), TncState::Off);
        assert_eq!(tnc_state("", true, false, Some("x"), false), TncState::Off);
        assert_eq!(
            tnc_state("COM16", false, false, None, false),
            TncState::Waiting
        );
        assert_eq!(
            tnc_state("COM16", false, true, None, false),
            TncState::Connected("COM16".into())
        );
        assert_eq!(
            tnc_state("COM16", false, false, Some("denied"), false),
            TncState::Error("denied".into())
        );
        // N1MM not open (or closed): waiting for it, not an error
        assert_eq!(
            tnc_state("COM16", false, false, Some("not answering"), true),
            TncState::WaitingForN1mm
        );
        assert_eq!(
            tnc_state("COM16", true, false, Some("denied"), false),
            TncState::Disconnected
        );
    }

    #[cfg(unix)]
    #[test]
    fn disconnect_closes_at_once_and_nothing_reopens_it_by_itself() {
        let d = dir("disconnect");
        let cap = pipe(&d, "com5");
        let name = cap.name();
        let mut t = TncOutput::default();
        assert!(open_now(&mut t, name).is_empty());
        assert!(t.is_open());
        assert!(t.disconnect().is_none());
        assert!(!t.is_open());
        // the window asks for no port while disconnected
        assert!(t.sync(None).is_none());
        assert!(!t.is_open());
        cap.finish();
    }
}
