//! The work area of the operator (Ragchew, Contest, DX, Learn), shared by the window and the page.

use serde::{Deserialize, Serialize};

/// A work area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Workspace {
    /// Casual conversation: the notes of the QSO.
    #[default]
    Ragchew,
    /// A contest, next to the logging program: the exchange.
    Contest,
    /// Chasing a DX station: the rhythm of the DX station.
    Dx,
    /// Learning to copy by ear on live signals (M49): the decoder is the answer key, its text is revealed late.
    Learn,
}

impl Workspace {
    /// All areas in the order of the switch.
    pub const ALL: [Workspace; 4] = [
        Workspace::Ragchew,
        Workspace::Contest,
        Workspace::Dx,
        Workspace::Learn,
    ];

    /// The stored value (settings file, JSON): `ragchew`, `contest`, `dx` or `learn`.
    pub fn as_str(self) -> &'static str {
        match self {
            Workspace::Ragchew => "ragchew",
            Workspace::Contest => "contest",
            Workspace::Dx => "dx",
            Workspace::Learn => "learn",
        }
    }

    /// Parses a stored value; unknown text gives Ragchew.
    pub fn parse(s: &str) -> Workspace {
        match s {
            "contest" => Workspace::Contest,
            "dx" => Workspace::Dx,
            "learn" => Workspace::Learn,
            _ => Workspace::Ragchew,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_match_serde() {
        for w in Workspace::ALL {
            assert_eq!(Workspace::parse(w.as_str()), w);
            assert_eq!(
                serde_json::to_string(&w).unwrap(),
                format!("\"{}\"", w.as_str())
            );
        }
        assert_eq!(Workspace::parse("nope"), Workspace::Ragchew);
        assert_eq!(Workspace::default(), Workspace::Ragchew);
    }
}
