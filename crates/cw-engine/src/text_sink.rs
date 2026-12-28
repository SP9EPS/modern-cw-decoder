//! Text sinks: decoded text turned into bytes for an output port (SPEC §14, N1MM via TNC).
//!
//! A sink only formats; opening and writing the port is the caller's job (`cw-cli`, `cw-app`).

use crate::engine::EngineEvent;
use cw_core::token::token_str;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;

/// A line ends after a pause in the text longer than this, in seconds of stream time
/// (decision 2026-11-21, *(tuned)*: to be checked in T12.3).
pub const LINE_BREAK_PAUSE_S: f64 = cw_lang::over::PARAGRAPH_GAP_S;

/// Turns decoded text into the bytes to write to an output (e.g. a serial port).
pub trait TextSink {
    /// Takes a piece of decoded text and returns the bytes to write now (may be empty).
    fn push_text(&mut self, text: &str) -> Vec<u8>;
    /// Ends the current line and returns the bytes to write (empty if the line is empty).
    fn end_line(&mut self) -> Vec<u8>;
    /// Like `push_text` for text at `time_s` (stream time); a sink may end the line first.
    /// Default: `push_text`, time ignored.
    fn push_timed(&mut self, text: &str, time_s: f64) -> Vec<u8> {
        let _ = time_s;
        self.push_text(text)
    }
    /// Stream time has reached `now_s` without new text; returns the bytes to write now.
    /// Default: nothing.
    fn tick(&mut self, now_s: f64) -> Vec<u8> {
        let _ = now_s;
        Vec::new()
    }
}

/// Plain ASCII lines ended with CRLF.
///
/// Printable ASCII (0x20..=0x7E) passes unchanged; any other character becomes a space.
/// Runs of spaces collapse to one, a line never starts or ends with a space, and an
/// empty line is never written (a line made only of spaces is empty). With timed text
/// (`push_timed`, `tick`) a line also ends after a pause longer than the sink's pause
/// (`LINE_BREAK_PAUSE_S` by default).
#[derive(Debug)]
pub struct AsciiLineSink {
    /// Bytes already returned on the current line.
    line_len: usize,
    /// A space is waiting for the next non-space character.
    pending_space: bool,
    /// Line break after a pause longer than this (seconds); `None` = never.
    pause_s: Option<f64>,
    /// Stream time of the last timed text.
    last_time_s: Option<f64>,
}

impl Default for AsciiLineSink {
    fn default() -> Self {
        Self::with_pause(Some(LINE_BREAK_PAUSE_S))
    }
}

impl AsciiLineSink {
    /// A sink at the start of an empty line, ending lines after `LINE_BREAK_PAUSE_S`.
    pub fn new() -> Self {
        Self::default()
    }

    /// A sink ending lines after a pause longer than `pause_s` seconds (`None`: only on
    /// `end_line`).
    pub fn with_pause(pause_s: Option<f64>) -> Self {
        AsciiLineSink {
            line_len: 0,
            pending_space: false,
            pause_s,
            last_time_s: None,
        }
    }

    /// Whether the sink is at the start of a line (nothing returned on it yet).
    pub fn at_line_start(&self) -> bool {
        self.line_len == 0
    }

    /// Whether more than the pause has passed since the last timed text at `now_s`.
    fn paused(&self, now_s: f64) -> bool {
        match (self.pause_s, self.last_time_s) {
            (Some(p), Some(t)) => now_s - t > p,
            _ => false,
        }
    }
}

impl TextSink for AsciiLineSink {
    fn push_text(&mut self, text: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(text.len());
        for c in text.chars() {
            let b = if (' '..='~').contains(&c) {
                c as u8
            } else {
                b' '
            };
            if b == b' ' {
                // a space counts only after some text on the line
                self.pending_space = self.line_len > 0;
                continue;
            }
            if self.pending_space {
                out.push(b' ');
                self.line_len += 1;
                self.pending_space = false;
            }
            out.push(b);
            self.line_len += 1;
        }
        out
    }

    fn end_line(&mut self) -> Vec<u8> {
        self.pending_space = false;
        if self.line_len == 0 {
            return Vec::new();
        }
        self.line_len = 0;
        b"\r\n".to_vec()
    }

    fn push_timed(&mut self, text: &str, time_s: f64) -> Vec<u8> {
        let mut out = if self.paused(time_s) {
            self.end_line()
        } else {
            Vec::new()
        };
        self.last_time_s = Some(time_s);
        out.extend(self.push_text(text));
        out
    }

    fn tick(&mut self, now_s: f64) -> Vec<u8> {
        if self.paused(now_s) {
            self.end_line()
        } else {
            Vec::new()
        }
    }
}

/// Feeds one engine event to `sink` and writes the resulting bytes to `out`.
///
/// `Char` events give their text at their stream time (`TextSink::push_timed`); an RTTY carriage return
/// or line feed (`DecodedChar::line_break`, SPEC §17.4) ends the line; `ChannelClosed` ends the line;
/// other events are ignored.
/// Events of all channels go to the same sink: the caller selects the events (one stream
/// per output). The output is flushed after each write.
pub fn write_event<S: TextSink, W: Write>(
    sink: &mut S,
    event: &EngineEvent,
    out: &mut W,
) -> std::io::Result<()> {
    let bytes = match event {
        EngineEvent::Char { ch, .. } if ch.line_break => sink.end_line(),
        EngineEvent::Char { ch, .. } => match token_str(ch.token) {
            Some(s) => sink.push_timed(s, ch.time_s),
            None => return Ok(()),
        },
        EngineEvent::ChannelClosed { .. } => sink.end_line(),
        _ => return Ok(()),
    };
    write_bytes(&bytes, out)
}

/// Tells `sink` that stream time reached `now_s` and writes what it returns (e.g. the line end
/// after a pause) to `out`. Call after each block of audio.
pub fn write_tick<S: TextSink, W: Write>(
    sink: &mut S,
    now_s: f64,
    out: &mut W,
) -> std::io::Result<()> {
    let bytes = sink.tick(now_s);
    write_bytes(&bytes, out)
}

/// Ends the current line of `sink` and writes it to `out` (call at the end of the stream).
pub fn finish_line<S: TextSink, W: Write>(sink: &mut S, out: &mut W) -> std::io::Result<()> {
    let bytes = sink.end_line();
    write_bytes(&bytes, out)
}

/// The path to open for a TNC port name: a bare `COMn` becomes `\\.\COMn` when `windows`
/// (needed for COM10 and above); anything else is used as given.
pub fn tnc_port_path(name: &str, windows: bool) -> PathBuf {
    let b = name.as_bytes();
    let is_com =
        b.len() > 3 && b[..3].eq_ignore_ascii_case(b"COM") && b[3..].iter().all(u8::is_ascii_digit);
    if windows && is_com {
        PathBuf::from(format!(r"\\.\{name}"))
    } else {
        PathBuf::from(name)
    }
}

/// Why a TNC port was not opened.
#[derive(Debug, thiserror::Error)]
pub enum TncPortError {
    /// On Windows the name is not `COMn` or `\\.\COMn`.
    #[error(r"{0:?} is not a serial port name (use COMn or \\.\COMn)")]
    NotASerialName(String),
    /// The path exists but is not a serial device (a regular file or a directory); it is never
    /// opened, so it is never changed.
    #[error("{0:?} is not a serial device; a file is never opened as a TNC port")]
    NotADevice(String),
    /// The system refused to open the port (not found, in use, no permission).
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Whether `path` (as returned by [`tnc_port_path`]) is `\\.\COMn`.
fn is_windows_serial_path(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 7
        && b.starts_with(br"\\.\")
        && b[4..7].eq_ignore_ascii_case(b"COM")
        && b[7..].iter().all(u8::is_ascii_digit)
}

/// The path to open for `name`, or the reason the name cannot be a serial port.
/// With `windows` only `COMn` and `\\.\COMn` pass; other systems check the file type on open.
fn checked_port_path(name: &str, windows: bool) -> Result<PathBuf, TncPortError> {
    let path = tnc_port_path(name, windows);
    if windows && !is_windows_serial_path(&path.to_string_lossy()) {
        return Err(TncPortError::NotASerialName(name.to_string()));
    }
    Ok(path)
}

/// Unix: a character device (a tty) or a named pipe (a bridge to another program, and the
/// test stand-in for a port). Never a regular file, directory or socket.
#[cfg(unix)]
fn is_port_file_type(ft: std::fs::FileType) -> bool {
    use std::os::unix::fs::FileTypeExt;
    ft.is_char_device() || ft.is_fifo()
}

/// Opens a TNC port for writing only (nothing is ever read from it, SPEC §14). Only a serial
/// device is accepted (Windows: `COMn` or `\\.\COMn`; Unix: a character device or a named
/// pipe); a regular file or directory is refused with [`TncPortError::NotADevice`]. The port is
/// never created or truncated, so a mistyped file name cannot damage the file.
pub fn open_tnc_port(name: &str) -> Result<File, TncPortError> {
    let path = checked_port_path(name, cfg!(windows))?;
    #[cfg(unix)]
    if !is_port_file_type(std::fs::metadata(&path)?.file_type()) {
        return Err(TncPortError::NotADevice(name.to_string()));
    }
    let file = std::fs::OpenOptions::new().write(true).open(&path)?;
    // the file may have changed between the check and the open: check the open handle too
    #[cfg(unix)]
    if !is_port_file_type(file.metadata()?.file_type()) {
        return Err(TncPortError::NotADevice(name.to_string()));
    }
    Ok(file)
}

/// How long [`check_tnc_port`] waits for the one-off open on Windows (a port that exists answers in
/// milliseconds; one that does not answer in this time is left to the retrying link).
#[cfg_attr(unix, allow(dead_code))]
const PORT_PROBE_WINDOW: std::time::Duration = std::time::Duration::from_millis(300);

/// Runs `open` in a helper thread and waits up to `window` for it. Only "not found" is an answer
/// that counts (the port does not exist: an error at once); success, any other error (in use, no
/// permission) and no answer in time all give `Ok`, because the link opens the port again by itself.
/// A thread that does not answer is left to end on its own and drops what it opened; `hold` lives in
/// that thread until the handle is closed (a [`crate::tnc_link::PortHold`]: the link waits for it, so
/// a late open of the probe cannot make the link's first open fail with "access denied").
#[cfg_attr(unix, allow(dead_code))]
fn probe_open<T: Send + 'static>(
    open: impl FnOnce() -> std::io::Result<T> + Send + 'static,
    window: std::time::Duration,
    hold: impl Send + 'static,
) -> std::io::Result<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("tnc-probe".into())
        .spawn(move || {
            // the opened handle is dropped here, before the caller goes on
            tx.send(open().map(drop)).ok();
            drop(hold);
        });
    if spawned.is_err() {
        return Ok(());
    }
    match rx.recv_timeout(window) {
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The checks of [`check_tnc_port`] for either system (`windows` chooses the rules of the name);
/// `exists` says whether the port is there: it gets the path to open and returns the error "not
/// found" when it is not.
fn check_port_with(
    name: &str,
    windows: bool,
    exists: impl FnOnce(&std::path::Path) -> Result<(), TncPortError>,
) -> Result<(), TncPortError> {
    let path = checked_port_path(name, windows)?;
    exists(&path)
}

/// Checks a TNC port name without keeping the port: the name is a serial name (Windows) and the
/// port exists. Unix: the path is a character device or a named pipe (looked at, not opened).
/// Windows: one opening for writing in a helper thread, which waits up to 300 ms; "not found"
/// (`ERROR_FILE_NOT_FOUND`, `ERROR_PATH_NOT_FOUND`) is an error at once, any other result or no
/// answer is `Ok` (the link opens the port itself and reports what it finds). Never waits long: a wrong
/// name is reported by `cw-cli` before the background open starts.
pub fn check_tnc_port(name: &str) -> Result<(), TncPortError> {
    #[cfg(unix)]
    {
        check_port_with(name, false, |path| {
            if is_port_file_type(std::fs::metadata(path)?.file_type()) {
                Ok(())
            } else {
                Err(TncPortError::NotADevice(name.to_string()))
            }
        })
    }
    #[cfg(not(unix))]
    {
        check_port_with(name, cfg!(windows), |path| {
            let p = path.to_path_buf();
            Ok(probe_open(
                move || std::fs::OpenOptions::new().write(true).open(p),
                PORT_PROBE_WINDOW,
                crate::tnc_link::hold_port(name),
            )?)
        })
    }
}

/// A text sink and the output it writes to: the TNC stream of `cw-cli` and `cw-app`.
#[derive(Debug)]
pub struct TncWriter<W: Write> {
    sink: AsciiLineSink,
    out: W,
}

impl TncWriter<File> {
    /// Opens the named port (see [`open_tnc_port`]) with an [`AsciiLineSink`].
    pub fn open(name: &str) -> Result<Self, TncPortError> {
        Ok(Self::new(open_tnc_port(name)?))
    }
}

impl<W: Write> TncWriter<W> {
    /// Writes to `out` through a new [`AsciiLineSink`].
    pub fn new(out: W) -> Self {
        TncWriter {
            sink: AsciiLineSink::new(),
            out,
        }
    }

    /// Writes what one engine event gives (see [`write_event`]).
    pub fn event(&mut self, event: &EngineEvent) -> std::io::Result<()> {
        write_event(&mut self.sink, event, &mut self.out)
    }

    /// Stream time reached `now_s` (see [`write_tick`]).
    pub fn tick(&mut self, now_s: f64) -> std::io::Result<()> {
        write_tick(&mut self.sink, now_s, &mut self.out)
    }

    /// Ends the current line (see [`finish_line`]); call before dropping the writer.
    pub fn finish(&mut self) -> std::io::Result<()> {
        finish_line(&mut self.sink, &mut self.out)
    }

    /// The output (for tests).
    pub fn get_ref(&self) -> &W {
        &self.out
    }
}

fn write_bytes<W: Write>(bytes: &[u8], out: &mut W) -> std::io::Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    out.write_all(bytes)?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::decoder::DecodedChar;
    use cw_core::token::encode;

    fn run(parts: &[&str]) -> Vec<u8> {
        let mut s = AsciiLineSink::new();
        let mut out = Vec::new();
        for p in parts {
            if *p == "\n" {
                out.extend(s.end_line());
            } else {
                out.extend(s.push_text(p));
            }
        }
        out.extend(s.end_line());
        out
    }

    #[test]
    fn the_sink_knows_whether_it_is_at_the_start_of_a_line() {
        let mut sink = AsciiLineSink::new();
        assert!(sink.at_line_start());
        sink.push_text("CQ");
        assert!(!sink.at_line_start());
        sink.end_line();
        assert!(sink.at_line_start());
    }

    #[cfg(unix)]
    #[test]
    fn check_refuses_a_plain_file_and_a_missing_path_without_opening() {
        let d = cw_testkit::temp_dir().join(format!("cw-sink-chk-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("log.adi");
        std::fs::write(&f, b"x").unwrap();
        assert!(matches!(
            check_tnc_port(f.to_str().unwrap()),
            Err(TncPortError::NotADevice(_))
        ));
        assert!(matches!(
            check_tnc_port(d.join("none").to_str().unwrap()),
            Err(TncPortError::Io(_))
        ));
        assert!(check_tnc_port("/dev/null").is_ok());
        std::fs::remove_dir_all(&d).ok();
    }

    /// The Windows branch of `check_tnc_port`, on any system: the name rules, "not found" at once,
    /// other errors and a silent port are left to the link.
    #[test]
    fn the_windows_check_reports_a_missing_port_at_once_and_nothing_else() {
        use std::io::{Error, ErrorKind};
        use std::time::{Duration, Instant};
        let win = |name: &str, r: fn() -> std::io::Result<()>| {
            check_port_with(name, true, |_| {
                Ok(probe_open(r, Duration::from_millis(100), ())?)
            })
        };
        // a port that is not there (os error 2 / 3 are `NotFound`): an error with the system's text
        let t0 = Instant::now();
        let e = win("COM99", || {
            Err(Error::new(ErrorKind::NotFound, "no such port"))
        });
        assert!(matches!(e, Err(TncPortError::Io(ref io)) if io.kind() == ErrorKind::NotFound));
        // answered by the open itself, not by the 100 ms window running out (a loaded machine is slack)
        assert!(
            t0.elapsed() < Duration::from_millis(1500),
            "answered at once"
        );
        // it opens, it is in use (access denied), or something else: the link deals with it
        assert!(win("COM3", || Ok(())).is_ok());
        assert!(win("COM3", || Err(Error::new(
            ErrorKind::PermissionDenied,
            "denied"
        )))
        .is_ok());
        assert!(win("COM3", || Err(Error::other("odd"))).is_ok());
        // an open that does not return: no answer in the window is not an error and does not hang
        // the open blocks until the test lets it go: the check returns without it (no timing bound)
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let r = check_port_with("COM3", true, move |_| {
            Ok(probe_open(
                move || {
                    gate.recv().ok();
                    Ok(())
                },
                Duration::from_millis(100),
                (),
            )?)
        });
        assert!(r.is_ok(), "no answer in the window is not an error");
        release.send(()).ok();
        // the name rules come first
        assert!(matches!(
            win("/dev/ttyS0", || Ok(())),
            Err(TncPortError::NotASerialName(_))
        ));
    }

    #[test]
    fn ascii_passes_and_a_line_ends_with_crlf() {
        assert_eq!(run(&["CQ TEST DE SP9ABC K"]), b"CQ TEST DE SP9ABC K\r\n");
        assert_eq!(run(&["C", "Q", " ", "<AR>"]), b"CQ <AR>\r\n");
        assert_eq!(run(&["a/b?=.,"]), b"a/b?=.,\r\n");
    }

    #[test]
    fn non_ascii_and_control_characters_become_spaces() {
        assert_eq!(run(&["SPĄ9"]), b"SP 9\r\n");
        assert_eq!(run(&["A\tB\rC\nD\u{7f}E"]), b"A B C D E\r\n");
        assert_eq!(run(&["Ω€"]), b"");
    }

    #[test]
    fn runs_of_spaces_collapse_and_edges_are_trimmed() {
        assert_eq!(run(&["   A    B   "]), b"A B\r\n");
        assert_eq!(run(&["A", " ", " ", " ", "B"]), b"A B\r\n");
        // a trailing space is not written before the line end
        let mut s = AsciiLineSink::new();
        assert_eq!(s.push_text("A "), b"A");
        assert_eq!(s.end_line(), b"\r\n");
        assert_eq!(s.push_text(" B"), b"B", "no leading space on a new line");
    }

    #[test]
    fn empty_text_and_space_only_lines_write_nothing() {
        assert_eq!(run(&[]), b"");
        assert_eq!(run(&[""]), b"");
        assert_eq!(run(&["   ", "\n", " ", "\n", "\n"]), b"");
        assert_eq!(run(&["A", "\n", "   ", "\n", "B"]), b"A\r\nB\r\n");
        let mut s = AsciiLineSink::new();
        assert!(s.push_text("").is_empty());
        assert!(s.end_line().is_empty());
    }

    #[test]
    fn a_pause_longer_than_3_s_ends_the_line() {
        let mut s = AsciiLineSink::new();
        let mut out = Vec::new();
        out.extend(s.push_timed("A", 10.0));
        out.extend(s.push_timed("B", 12.9)); // 2.9 s: same line
        out.extend(s.push_timed(" ", 13.0));
        out.extend(s.push_timed("C", 16.1)); // 3.1 s: new line, no space before C
        out.extend(s.end_line());
        assert_eq!(out, b"AB\r\nC\r\n");
    }

    #[test]
    fn tick_ends_the_line_once_after_a_pause() {
        let mut s = AsciiLineSink::new();
        let mut out = Vec::new();
        out.extend(s.push_timed("CQ", 1.0));
        out.extend(s.tick(3.9));
        assert_eq!(out, b"CQ", "not yet");
        out.extend(s.tick(4.1));
        out.extend(s.tick(5.0));
        out.extend(s.tick(60.0));
        assert_eq!(out, b"CQ\r\n", "one line end, no empty lines");
        out.extend(s.push_timed("K", 61.0));
        out.extend(s.end_line());
        assert_eq!(out, b"CQ\r\nK\r\n");
    }

    #[test]
    fn without_a_pause_only_end_line_breaks() {
        let mut s = AsciiLineSink::with_pause(None);
        let mut out = Vec::new();
        out.extend(s.push_timed("A", 0.0));
        out.extend(s.tick(100.0));
        out.extend(s.push_timed("B", 200.0));
        out.extend(s.end_line());
        assert_eq!(out, b"AB\r\n");
        // untimed text never breaks on its own
        let mut s = AsciiLineSink::new();
        assert_eq!(s.push_text("A"), b"A");
        assert!(s.tick(1e9).is_empty());
    }

    fn ch(channel: u32, c: &str) -> EngineEvent {
        EngineEvent::Char {
            channel,
            ch: DecodedChar::new(
                if c == " " {
                    cw_core::token::SPACE
                } else {
                    encode(c).unwrap()[0]
                },
                0.0,
                1.0,
            ),
        }
    }

    #[test]
    fn tnc_port_names() {
        assert_eq!(tnc_port_path("COM16", true), PathBuf::from(r"\\.\COM16"));
        assert_eq!(tnc_port_path("com3", true), PathBuf::from(r"\\.\com3"));
        assert_eq!(
            tnc_port_path(r"\\.\COM16", true),
            PathBuf::from(r"\\.\COM16")
        );
        assert_eq!(tnc_port_path("COM", true), PathBuf::from("COM"));
        assert_eq!(tnc_port_path("COMX1", true), PathBuf::from("COMX1"));
        assert_eq!(tnc_port_path("ĄCOM1", true), PathBuf::from("ĄCOM1"));
        assert_eq!(tnc_port_path("COM16", false), PathBuf::from("COM16"));
        assert_eq!(tnc_port_path("/tmp/x", false), PathBuf::from("/tmp/x"));
    }

    #[test]
    fn tnc_writer_writes_lines_to_a_vec() {
        let mut w = TncWriter::new(Vec::new());
        w.event(&ch(0, "C")).unwrap();
        w.event(&ch(0, "Q")).unwrap();
        w.tick(1.0).unwrap();
        w.finish().unwrap();
        assert_eq!(w.get_ref(), b"CQ\r\n");
    }

    fn tmp(name: &str) -> PathBuf {
        let d = cw_testkit::temp_dir().join(format!("cw-tnc-{}-{name}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[cfg(unix)]
    #[test]
    fn tnc_writer_writes_to_a_pipe() {
        let dir = tmp("pipe");
        let cap = cw_testkit::FifoCapture::new(dir.join("port"));
        let mut f = TncWriter::open(cap.name()).unwrap();
        f.event(&ch(0, "K")).unwrap();
        f.finish().unwrap();
        drop(f);
        assert_eq!(cap.finish(), b"K\r\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn tnc_port_accepts_a_character_device() {
        assert!(TncWriter::open("/dev/null").is_ok());
    }

    #[test]
    fn a_regular_file_is_never_opened_as_a_port() {
        let dir = tmp("file");
        let path = dir.join("log.adi");
        std::fs::write(&path, b"precious data").unwrap();
        let name = path.to_str().unwrap();
        let e = TncWriter::open(name).unwrap_err();
        #[cfg(unix)]
        assert!(matches!(e, TncPortError::NotADevice(_)), "{e}");
        #[cfg(windows)]
        assert!(matches!(e, TncPortError::NotASerialName(_)), "{e}");
        assert!(e.to_string().contains("log.adi"), "{e}");
        assert_eq!(std::fs::read(&path).unwrap(), b"precious data");
        // a directory, an empty name and a missing path are errors too, and nothing is created
        assert!(TncWriter::open(dir.to_str().unwrap()).is_err());
        assert!(TncWriter::open("").is_err());
        let missing = dir.join("no/such");
        assert!(TncWriter::open(missing.to_str().unwrap()).is_err());
        let new = dir.join("new.txt");
        assert!(TncWriter::open(new.to_str().unwrap()).is_err());
        assert!(!new.exists(), "a missing port is not created");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn windows_names_are_only_com_ports() {
        for ok in ["COM1", "com16", r"\\.\COM3", r"\\.\com10"] {
            assert!(checked_port_path(ok, true).is_ok(), "{ok}");
        }
        for bad in [
            r"C:\Users\ja\log.adi",
            "log.adi",
            "COM",
            "COMX1",
            r"\\.\COM",
            r"\\.\pipe\x",
            r"\\.\C:",
            r"\\?\COM1",
            r"..\COM1",
            r"\\.\COM1\x",
            "",
        ] {
            assert!(
                matches!(
                    checked_port_path(bad, true),
                    Err(TncPortError::NotASerialName(_))
                ),
                "{bad}"
            );
        }
        // other systems decide by the file type when opening
        assert!(checked_port_path("/dev/ttyUSB0", false).is_ok());
    }

    #[test]
    fn events_write_to_a_vec() {
        let mut s = AsciiLineSink::new();
        let mut out: Vec<u8> = Vec::new();
        let events = [
            ch(0, "C"),
            ch(0, "Q"),
            ch(0, " "),
            ch(0, "K"),
            ch(0, " "),
            EngineEvent::ChannelOpened {
                channel: 1,
                freq_hz: 600.0,
                time_s: 1.0,
            },
            EngineEvent::ChannelClosed {
                channel: 0,
                time_s: 2.0,
            },
            ch(1, "E"),
            EngineEvent::Char {
                channel: 1,
                ch: DecodedChar::new(cw_core::token::BLANK, 0.0, 1.0),
            },
        ];
        for e in &events {
            write_event(&mut s, e, &mut out).unwrap();
        }
        write_tick(&mut s, 2.0, &mut out).unwrap();
        assert_eq!(out, b"CQ K\r\nE", "2 s after the last character: same line");
        write_tick(&mut s, 3.5, &mut out).unwrap();
        assert_eq!(out, b"CQ K\r\nE\r\n", "3.5 s: the line ends");
        finish_line(&mut s, &mut out).unwrap();
        assert_eq!(out, b"CQ K\r\nE\r\n");
        // finishing twice adds nothing
        finish_line(&mut s, &mut out).unwrap();
        assert_eq!(out, b"CQ K\r\nE\r\n");
    }

    #[test]
    fn an_rtty_line_break_ends_the_line_with_crlf() {
        let mut s = AsciiLineSink::with_pause(None);
        let mut out = Vec::new();
        let tok = |c: &str| {
            if c == " " {
                cw_core::token::SPACE
            } else {
                cw_core::token::encode(c).unwrap()[0]
            }
        };
        let send = |s: &mut AsciiLineSink, out: &mut Vec<u8>, ch: DecodedChar| {
            let e = EngineEvent::Char { channel: 0, ch };
            write_event(s, &e, out).unwrap();
        };
        // a line break before any text writes nothing
        send(&mut s, &mut out, DecodedChar::line_break(0.1, 1.0));
        assert!(out.is_empty());
        for (i, c) in ["C", "Q", " "].iter().enumerate() {
            send(&mut s, &mut out, DecodedChar::new(tok(c), i as f64, 1.0));
        }
        // CR LF: one line end, not two
        send(&mut s, &mut out, DecodedChar::line_break(3.0, 1.0));
        send(&mut s, &mut out, DecodedChar::line_break(3.2, 1.0));
        send(&mut s, &mut out, DecodedChar::new(tok("K"), 3.4, 1.0));
        assert_eq!(out, b"CQ\r\nK");
        // an ordinary space is still a space
        send(
            &mut s,
            &mut out,
            DecodedChar::new(cw_core::token::SPACE, 3.6, 1.0),
        );
        send(&mut s, &mut out, DecodedChar::new(tok("E"), 3.8, 1.0));
        assert_eq!(out, b"CQ\r\nK E");
    }
}
