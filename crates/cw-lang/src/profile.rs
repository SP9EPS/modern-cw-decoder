//! Context profiles: *General*, *Contest* and *DX* (M10). A profile is a set of scorers for the
//! beam search, not another model: the acoustic model and the features do not change, and the
//! guard of the revision (the context may not override a much worse acoustic reading) applies to
//! every profile.

use crate::beam::Scorer;
use crate::error::LangError;
use crate::exchange::{ExchangeFormat, ExchangeScorer};
use crate::phrase::DxScorer;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// How the operator wants the decoder to read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextProfile {
    /// Plain conversation (ragchew) and everything else: the language model and the callsign book
    /// only (the behaviour of M8).
    #[default]
    General,
    /// A contest: the exchange has a format.
    Contest {
        /// What follows the report.
        exchange: ExchangeFormat,
    },
    /// An expedition: its callsign (if known) and fixed phrases.
    Dx {
        /// The expedition's callsign.
        dx_call: Option<String>,
    },
}

/// Whether `s` has the shape of a callsign: [`cw_core::score::has_callsign_form`] (3-14 characters of `A-Z`, `0-9` and
/// `/`, with at least one letter and one digit), not starting or ending with `/`. A report word (`5NN`) passes, unlike
/// [`cw_core::score::callsign_shaped`].
pub fn valid_call(s: &str) -> bool {
    cw_core::score::has_callsign_form(s) && !s.starts_with('/') && !s.ends_with('/')
}

impl ContextProfile {
    /// Checks the profile: a DX callsign must look like a callsign, a list must not be empty.
    pub fn validate(&self) -> Result<(), LangError> {
        match self {
            ContextProfile::General => Ok(()),
            ContextProfile::Contest { exchange } => match exchange {
                ExchangeFormat::RstList(l) if l.is_empty() => {
                    Err(LangError::Invalid("the exchange list is empty".into()))
                }
                ExchangeFormat::OneOf(v) | ExchangeFormat::AllOf(v) if v.is_empty() => Err(
                    LangError::Invalid("the list of alternatives is empty".into()),
                ),
                _ => Ok(()),
            },
            ContextProfile::Dx { dx_call } => match dx_call {
                Some(c) if !valid_call(c) => Err(LangError::Invalid(format!(
                    "'{c}' is not a valid callsign (letters, digits and '/', e.g. 3Y0J)"
                ))),
                _ => Ok(()),
            },
        }
    }

    /// The scorers this profile adds to the language model and the callsign book.
    pub fn extra_scorers(&self) -> Vec<Box<dyn Scorer>> {
        match self {
            ContextProfile::General => Vec::new(),
            ContextProfile::Contest { exchange } => {
                vec![Box::new(ExchangeScorer::new(exchange.clone()))]
            }
            ContextProfile::Dx { dx_call } => vec![Box::new(DxScorer::new(dx_call.clone()))],
        }
    }

    /// Short name for the interface and the logs.
    pub fn label(&self) -> String {
        match self {
            ContextProfile::General => "general".to_string(),
            ContextProfile::Contest { exchange } => match exchange {
                ExchangeFormat::RstZone => "contest (zone)".to_string(),
                ExchangeFormat::RstSerial => "contest (serial)".to_string(),
                ExchangeFormat::RstList(_) => "contest (list)".to_string(),
                ExchangeFormat::RstAny => "contest".to_string(),
                ExchangeFormat::RstItuZone => "contest (ITU zone)".to_string(),
                ExchangeFormat::RstPower => "contest (power)".to_string(),
                ExchangeFormat::RstAge => "contest (age)".to_string(),
                ExchangeFormat::OneOf(_) => "contest (alternatives)".to_string(),
                ExchangeFormat::AllOf(_) => "contest (fields)".to_string(),
            },
            ContextProfile::Dx { dx_call: Some(c) } => format!("DX ({c})"),
            ContextProfile::Dx { dx_call: None } => "DX".to_string(),
        }
    }

    /// Builds a profile from command-line style options: `profile` is `general`, `contest` or
    /// `dx`; `exchange` is `zone`, `serial`, `any` or `list:FILE` (contest only, default `any`);
    /// `dx_call` goes with `dx` only. Combinations that do not belong together are an error.
    pub fn from_options(
        profile: &str,
        exchange: Option<&str>,
        dx_call: Option<&str>,
    ) -> Result<Self, LangError> {
        let bad = |m: &str| Err(LangError::Invalid(m.to_string()));
        let p = match profile.to_ascii_lowercase().as_str() {
            "general" => {
                if exchange.is_some() || dx_call.is_some() {
                    return bad(
                        "--exchange needs --profile contest and --dx-call needs --profile dx",
                    );
                }
                ContextProfile::General
            }
            "contest" => {
                if dx_call.is_some() {
                    return bad("--dx-call needs --profile dx");
                }
                let exchange = match exchange.unwrap_or("any") {
                    e if e.eq_ignore_ascii_case("zone") => ExchangeFormat::RstZone,
                    e if e.eq_ignore_ascii_case("serial") => ExchangeFormat::RstSerial,
                    e if e.eq_ignore_ascii_case("any") => ExchangeFormat::RstAny,
                    other => match other.strip_prefix("list:") {
                        Some(file) => {
                            let text = cw_core::limits::read_text_capped(
                                Path::new(file),
                                cw_core::limits::MAX_TEXT_FILE_BYTES,
                            )
                            .map_err(|e| {
                                LangError::Invalid(format!("exchange list {file}: {e}"))
                            })?;
                            ExchangeFormat::RstList(ExchangeFormat::list_from_text(&text)?)
                        }
                        None => {
                            return bad("--exchange must be zone, serial, any or list:FILE");
                        }
                    },
                };
                ContextProfile::Contest { exchange }
            }
            "dx" => {
                if exchange.is_some() {
                    return bad("--exchange needs --profile contest");
                }
                ContextProfile::Dx {
                    dx_call: dx_call.map(|c| c.trim().to_uppercase()),
                }
            }
            _ => return bad("--profile must be general, contest or dx"),
        };
        p.validate()?;
        Ok(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_call_differs_from_callsign_shaped_only_where_meant() {
        use cw_core::score::callsign_shaped;
        // a report word is a valid typed call shape, but not a callsign in a decoded text
        for w in ["5NN", "9NN"] {
            assert!(valid_call(w) && !callsign_shaped(w), "{w}");
        }
        // a `/` at an end is not a valid typed call, but a decoded word of callsign shape
        for w in ["/SP9ABC", "SP9ABC/"] {
            assert!(!valid_call(w) && callsign_shaped(w), "{w}");
        }
        for w in ["SP9ABC", "DL/K1ABC", "K1ABC/P", "AB", "sp9abc", "ENN", ""] {
            assert_eq!(valid_call(w), callsign_shaped(w), "{w}");
        }
    }

    #[test]
    fn callsign_shape() {
        for ok in ["3Y0J", "SP9ABC", "W1AW", "DL/K1ABC", "K1ABC/P", "9A1A"] {
            assert!(valid_call(ok), "{ok}");
        }
        for bad in [
            "",
            "AB",
            "ABC",
            "123",
            "sp9abc",
            "SP9 ABC",
            "/SP9ABC",
            "SP9ABC/",
            "SP9ABC??",
            "ABCDEFGHIJKLM9N",
        ] {
            assert!(!valid_call(bad), "{bad}");
        }
    }

    #[test]
    fn options_build_profiles_and_wrong_combinations_are_errors() {
        assert_eq!(
            ContextProfile::from_options("general", None, None).unwrap(),
            ContextProfile::General
        );
        assert_eq!(
            ContextProfile::from_options("contest", None, None).unwrap(),
            ContextProfile::Contest {
                exchange: ExchangeFormat::RstAny
            }
        );
        assert_eq!(
            ContextProfile::from_options("Contest", Some("zone"), None).unwrap(),
            ContextProfile::Contest {
                exchange: ExchangeFormat::RstZone
            }
        );
        assert_eq!(
            ContextProfile::from_options("dx", None, Some(" 3y0j ")).unwrap(),
            ContextProfile::Dx {
                dx_call: Some("3Y0J".into())
            }
        );
        assert_eq!(
            ContextProfile::from_options("dx", None, None).unwrap(),
            ContextProfile::Dx { dx_call: None }
        );
        for (p, e, d) in [
            ("general", Some("zone"), None),
            ("general", None, Some("3Y0J")),
            ("contest", None, Some("3Y0J")),
            ("dx", Some("zone"), None),
            ("dx", None, Some("not a call")),
            ("contest", Some("nonsense"), None),
            ("contest", Some("list:/no/such/file"), None),
            ("party", None, None),
        ] {
            assert!(
                ContextProfile::from_options(p, e, d).is_err(),
                "{p} {e:?} {d:?}"
            );
        }
    }

    #[test]
    fn a_list_file_is_read_and_an_empty_one_is_refused() {
        let d = cw_testkit::temp_dir().join(format!("cw-profile-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("pl.txt");
        std::fs::write(&f, "# provinces\nMAZ\nSLK\n").unwrap();
        let arg = format!("list:{}", f.display());
        let p = ContextProfile::from_options("contest", Some(&arg), None).unwrap();
        assert_eq!(
            p,
            ContextProfile::Contest {
                exchange: ExchangeFormat::RstList(vec!["MAZ".into(), "SLK".into()])
            }
        );
        std::fs::write(&f, "# nothing\n").unwrap();
        assert!(ContextProfile::from_options("contest", Some(&arg), None).is_err());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn profiles_survive_a_round_trip_through_json() {
        for p in [
            ContextProfile::General,
            ContextProfile::Contest {
                exchange: ExchangeFormat::RstSerial,
            },
            ContextProfile::Contest {
                exchange: ExchangeFormat::RstList(vec!["MAZ".into()]),
            },
            ContextProfile::Dx {
                dx_call: Some("3Y0J".into()),
            },
            ContextProfile::Dx { dx_call: None },
        ] {
            let s = serde_json::to_string(&p).unwrap();
            assert_eq!(
                serde_json::from_str::<ContextProfile>(&s).unwrap(),
                p,
                "{s}"
            );
        }
    }

    #[test]
    fn general_adds_no_scorers_and_the_others_add_one() {
        assert!(ContextProfile::General.extra_scorers().is_empty());
        assert_eq!(
            ContextProfile::Dx { dx_call: None }.extra_scorers().len(),
            1
        );
        assert_eq!(
            ContextProfile::Contest {
                exchange: ExchangeFormat::RstAny
            }
            .extra_scorers()
            .len(),
            1
        );
        assert!(ContextProfile::Contest {
            exchange: ExchangeFormat::RstList(vec![])
        }
        .validate()
        .is_err());
        assert_eq!(ContextProfile::default(), ContextProfile::General);
    }
}
