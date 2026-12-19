//! The errors of the radio clients.

/// Why a request to the radio did not give a value.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum RigError {
    /// The connection could not be opened or broke (the text of the system's error).
    #[error("connection: {0}")]
    Io(String),
    /// No answer within the time limit.
    #[error("no answer in time")]
    Timeout,
    /// The server's answer is not what the protocol says (the reason, without the content of the answer).
    #[error("bad answer: {0}")]
    Protocol(String),
    /// The server answered with an error code (`RPRT -n` of Hamlib).
    #[error("the radio server reported error {0}")]
    Rig(i32),
    /// The mode of the radio has no rule for the tone-to-radio-frequency conversion (not CW, CW-R, USB or LSB).
    #[error("mode not supported for the conversion")]
    UnsupportedMode,
    /// A frequency outside [`crate::FREQ_MIN_HZ`]..[`crate::FREQ_MAX_HZ`].
    #[error("frequency out of range")]
    OutOfRange,
}

impl From<std::io::Error> for RigError {
    fn from(e: std::io::Error) -> Self {
        match e.kind() {
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => RigError::Timeout,
            _ => RigError::Io(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_errors_become_a_timeout_or_a_connection_error() {
        let t: RigError = std::io::Error::from(std::io::ErrorKind::TimedOut).into();
        assert_eq!(t, RigError::Timeout);
        let w: RigError = std::io::Error::from(std::io::ErrorKind::WouldBlock).into();
        assert_eq!(w, RigError::Timeout);
        let c: RigError = std::io::Error::from(std::io::ErrorKind::ConnectionReset).into();
        assert!(matches!(c, RigError::Io(_)));
    }
}
