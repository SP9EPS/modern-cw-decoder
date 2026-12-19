//! The login conversation of a local cluster node as a state machine (no socket).
//!
//! The server sends [`PROMPT`]; the client answers with a callsign line; the server answers
//! with [`WELCOME`] and from then on only counts lines (cluster commands such as `sh/dx` or
//! `set/…` are read within the limits and ignored). Nothing from the client is echoed.

/// Longest line taken from the client, bytes; a longer line is dropped to its end.
pub const MAX_LINE: usize = 128;
/// Rejected logins before the connection is closed.
pub const MAX_ATTEMPTS: u8 = 3;
/// The login prompt (the text Win-Test documents for a DX-cluster login).
pub const PROMPT: &str = "Login: ";
/// The line sent after a successful login (fixed text, never the client's).
pub const WELCOME: &str = "Welcome to the local CW spot server.\r\n";
/// Longest accepted login callsign.
const LOGIN_MAX: usize = 15;

/// Why the automaton asks to close the connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// [`MAX_ATTEMPTS`] logins in a row were empty, too long or malformed.
    TooManyAttempts,
}

/// What the owner of the socket should do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Send this fixed text to the client.
    Send(&'static str),
    /// The client logged in with this (cleaned, display-only) callsign.
    LoggedIn(String),
    /// A line after the login was read and ignored.
    Command,
    /// Close the connection.
    Disconnect(Reason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    AwaitCall,
    LoggedIn,
    Closed,
}

/// Where the telnet command filter is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Iac {
    Data,
    /// After `IAC` (255).
    Command,
    /// After `IAC WILL/WONT/DO/DONT`: one option byte to skip.
    Option,
    /// Inside `IAC SB … IAC SE`.
    Sub,
    /// Inside a subnegotiation, after `IAC`.
    SubEscape,
}

/// The login automaton of one client.
#[derive(Debug)]
pub struct Login {
    state: State,
    line: Vec<u8>,
    overflow: bool,
    iac: Iac,
    after_cr: bool,
    attempts: u8,
}

impl Default for Login {
    fn default() -> Self {
        Self::new()
    }
}

impl Login {
    /// A fresh automaton; the owner sends [`PROMPT`] first.
    pub fn new() -> Self {
        Self {
            state: State::AwaitCall,
            line: Vec::with_capacity(MAX_LINE),
            overflow: false,
            iac: Iac::Data,
            after_cr: false,
            attempts: 0,
        }
    }

    /// `true` once the client logged in.
    pub fn is_logged_in(&self) -> bool {
        self.state == State::LoggedIn
    }

    /// `true` after [`Action::Disconnect`]; further bytes are ignored.
    pub fn is_closed(&self) -> bool {
        self.state == State::Closed
    }

    /// Feeds bytes read from the client (any chunking: many lines at once, half a line,
    /// random bytes) and returns the actions, in order. Memory use is bounded by
    /// [`MAX_LINE`] whatever the input.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Action> {
        let mut out = Vec::new();
        for &b in bytes {
            if self.state == State::Closed {
                break;
            }
            match self.iac {
                Iac::Data => {}
                Iac::Command => {
                    self.iac = match b {
                        251..=254 => Iac::Option,
                        250 => Iac::Sub,
                        _ => Iac::Data, // IAC IAC (literal 255) and two-byte commands: dropped
                    };
                    continue;
                }
                Iac::Option => {
                    self.iac = Iac::Data;
                    continue;
                }
                Iac::Sub => {
                    if b == 255 {
                        self.iac = Iac::SubEscape;
                    }
                    continue;
                }
                Iac::SubEscape => {
                    self.iac = if b == 240 { Iac::Data } else { Iac::Sub };
                    continue;
                }
            }
            if b == 255 {
                self.iac = Iac::Command;
                continue;
            }
            // CR, LF, CR LF and CR NUL each end exactly one line.
            if self.after_cr {
                self.after_cr = false;
                if b == b'\n' || b == 0 {
                    continue;
                }
            }
            match b {
                b'\r' | b'\n' => {
                    self.after_cr = b == b'\r';
                    self.end_line(&mut out);
                }
                _ if self.line.len() < MAX_LINE => self.line.push(b),
                _ => self.overflow = true,
            }
        }
        out
    }

    fn end_line(&mut self, out: &mut Vec<Action>) {
        let overflow = std::mem::take(&mut self.overflow);
        let call = if overflow {
            None
        } else {
            login_call(&self.line)
        };
        self.line.clear();
        match self.state {
            State::AwaitCall => match call {
                Some(c) => {
                    self.state = State::LoggedIn;
                    out.push(Action::LoggedIn(c));
                    out.push(Action::Send(WELCOME));
                }
                None => {
                    self.attempts += 1;
                    if self.attempts >= MAX_ATTEMPTS {
                        self.state = State::Closed;
                        out.push(Action::Disconnect(Reason::TooManyAttempts));
                    } else {
                        out.push(Action::Send(PROMPT));
                    }
                }
            },
            State::LoggedIn => out.push(Action::Command),
            State::Closed => {}
        }
    }
}

/// The callsign of a login line: 1–15 bytes of `A–Z a–z 0–9 / -` after trimming spaces and
/// tabs, upper-cased. Anything else (control bytes, non-ASCII, spaces inside) is refused.
fn login_call(line: &[u8]) -> Option<String> {
    let s = line.trim_ascii();
    let ok = !s.is_empty()
        && s.len() <= LOGIN_MAX
        && s.iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'/' || *b == b'-');
    ok.then(|| s.to_ascii_uppercase().into_iter().map(char::from).collect())
}
