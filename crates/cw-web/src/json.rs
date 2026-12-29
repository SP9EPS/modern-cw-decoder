//! Engine events as JSON for the page (`char`, `opened`, `closed`, `revision`, `settled`, `zone`, `error`).

use cw_core::token::{token_str, BLANK};
use cw_engine::{ChannelInfo, EngineEvent};
use serde::Serialize;

/// What the settings of the page say about the callsigns of ordinary traffic (T67.68): how many, from which days, and whether the
/// decoder of many stations has them too; `null` without them.
pub fn active_json(list: Option<&cw_lang::ActiveCalls>) -> String {
    let about = |l: &cw_lang::ActiveCalls| {
        let many = cw_engine::ACTIVE_CALLS_FOR_MANY;
        serde_json::json!({"calls": l.len(), "days": l.days(), "many": many})
    };
    list.map_or(serde_json::Value::Null, about).to_string()
}

/// One event as the page sees it; the field `type` names the variant.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum JsonEvent<'a> {
    Char {
        channel: u32,
        time_s: f64,
        text: &'a str,
        conf: f32,
        alt: Option<&'a str>,
        alt_prob: f32,
    },
    Opened {
        channel: u32,
        freq_hz: f64,
        time_s: f64,
    },
    Closed {
        channel: u32,
        time_s: f64,
    },
    Revision {
        channel: u32,
        t_start: f64,
        t_end: f64,
        raw: &'a str,
        ctx: &'a str,
        alternatives: &'a [String],
        /// `ctx` is the text of the second opinion (T67.7); written only when true.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        second: bool,
        /// `ctx` begins with a space only because of a long silence (T67.23); written only when true.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        apart: bool,
    },
    Error {
        message: &'a str,
    },
    /// The model failed: no more text comes (FUNC7.8).
    #[serde(rename = "decoder_stopped")]
    DecoderStopped {
        message: &'a str,
    },
    /// The text of the channel before `t` is searched and revised (T48.3; only with the rolling
    /// option). `late` revisions were dropped as too late since the previous such event.
    Settled {
        channel: u32,
        t: f64,
        late: u32,
    },
    /// The zone check found a zone that does not fit its sender (the page marks the end of the transmission, as the program).
    Zone {
        channel: u32,
        t_end: f64,
        warnings: Vec<JsonZone<'a>>,
    },
}

/// One zone warning as the page shows it: the zone as sent, the callsign it was checked against, the zones of its country.
#[derive(Serialize)]
struct JsonZone<'a> {
    call: &'a str,
    zone: u8,
    allowed: &'a [u8],
}

/// A finite number for the page: JSON has no NaN.
fn finite32(v: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

fn finite64(v: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

/// Another station begins to send with the letter stamped at `t` (T67.45): the page may begin a new line of the picture there (`web/lines.js`). It is no
/// character and no paragraph: `{"type":"turn","channel":0,"t":24.055}`.
pub fn turn_json(channel: u32, t: f64) -> String {
    let t = finite64(t);
    format!(r#"{{"type":"turn","channel":{channel},"t":{t:?}}}"#)
}

/// The end of a word that has no space in the text of the page (T67.41): `{"type":"wordend","channel":0,"t":24.055}`.
pub(crate) fn word_end_json(channel: u32, t: f64) -> String {
    let t = finite64(t);
    format!(r#"{{"type":"wordend","channel":{channel},"t":{t:?}}}"#)
}

fn convert(e: &EngineEvent) -> Option<JsonEvent<'_>> {
    Some(match e {
        EngineEvent::Char { channel, ch } => {
            let alt = if ch.alt_token != BLANK && ch.alt_prob > 0.0 {
                token_str(ch.alt_token)
            } else {
                None
            };
            JsonEvent::Char {
                channel: *channel,
                time_s: finite64(ch.time_s),
                text: token_str(ch.token)?,
                conf: finite32(ch.confidence),
                alt,
                alt_prob: if alt.is_some() {
                    finite32(ch.alt_prob)
                } else {
                    0.0
                },
            }
        }
        EngineEvent::ChannelOpened {
            channel,
            freq_hz,
            time_s,
        } => JsonEvent::Opened {
            channel: *channel,
            freq_hz: finite64(*freq_hz),
            time_s: finite64(*time_s),
        },
        EngineEvent::ChannelClosed { channel, time_s } => JsonEvent::Closed {
            channel: *channel,
            time_s: finite64(*time_s),
        },
        EngineEvent::Revision {
            channel,
            t_start,
            t_end,
            raw,
            ctx,
            alternatives,
            second,
            apart,
            ..
        } => JsonEvent::Revision {
            channel: *channel,
            t_start: finite64(*t_start),
            t_end: finite64(*t_end),
            raw,
            ctx,
            alternatives,
            second: *second,
            apart: *apart,
        },
        EngineEvent::Error(message) => JsonEvent::Error { message },
        EngineEvent::DecoderStopped(message) => JsonEvent::DecoderStopped { message },
        EngineEvent::Settled { channel, t, late } => JsonEvent::Settled {
            channel: *channel,
            t: finite64(*t),
            late: *late,
        },
        EngineEvent::ZoneWarnings {
            channel,
            t_end,
            warnings,
            ..
        } if !warnings.is_empty() => JsonEvent::Zone {
            channel: *channel,
            t_end: finite64(*t_end),
            warnings: warnings
                .iter()
                .map(|w| JsonZone {
                    call: &w.call,
                    zone: w.zone,
                    allowed: &w.allowed,
                })
                .collect(),
        },
        _ => return None,
    })
}

/// The JSON event of one zone warning (the page draws a sign for each warning the card is sure about, RU5-3).
pub fn zone_event_json(channel: u32, t_end: f64, w: &cw_engine::ZoneWarning) -> String {
    let e = JsonEvent::Zone {
        channel,
        t_end: finite64(t_end),
        warnings: vec![JsonZone {
            call: &w.call,
            zone: w.zone,
            allowed: &w.allowed,
        }],
    };
    serde_json::to_string(&e).unwrap_or_else(|_| "{}".to_string())
}

/// A JSON array with the events the page shows; other engine events are left out. Characters
/// without text (blank) are dropped. Never fails: an empty list is `[]`.
pub fn events_to_json(events: &[EngineEvent]) -> String {
    let list: Vec<JsonEvent<'_>> = events.iter().filter_map(convert).collect();
    serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string())
}

/// The JSON object of one engine event, or `None` for events the page does not show.
pub fn event_to_json(e: &EngineEvent) -> Option<String> {
    serde_json::to_string(&convert(e)?).ok()
}

/// Joins JSON objects into a JSON array.
pub fn join_objects(objects: &[String]) -> String {
    format!("[{}]", objects.join(","))
}

/// The alarm of the own callsign:
/// `{"type":"mycall","kind":"exact","channel":0,"t_start":1.0,"t_end":2.0,"heard":"SP9XYZ","freq_hz":600.0}`.
pub fn mycall_json(a: &cw_lang::alert::Alert) -> String {
    #[derive(Serialize)]
    #[serde(tag = "type", rename = "mycall")]
    struct M<'a> {
        kind: &'static str,
        channel: u32,
        t_start: f64,
        t_end: f64,
        /// The start of the transmission the match is in (the time the text shows; the lists use it).
        t_para: f64,
        heard: &'a str,
        freq_hz: f64,
        /// The watched callsign (K4); absent for an alarm about the own callsign.
        #[serde(skip_serializing_if = "Option::is_none")]
        watched: Option<&'a str>,
        /// A quiet watched callsign (the DX callsign of the card): the text underlines it (PD-3).
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        quiet: bool,
        /// Only the second opinion has the callsign there (T67.16).
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        second: bool,
    }
    serde_json::to_string(&M {
        watched: a.watched.as_deref(),
        quiet: a.quiet,
        second: a.second,
        kind: a.kind.as_str(),
        channel: a.channel,
        t_start: finite64(a.t_start),
        t_end: finite64(a.t_end),
        t_para: finite64(a.t_para),
        heard: &a.heard,
        freq_hz: finite64(a.freq_hz),
    })
    .unwrap_or_default()
}

/// The start of a paragraph: `{"type":"paragraph","channel":0,"t_start":5.0,"clock":"12:34:56"}`.
pub fn paragraph_json(p: &crate::paragraphs::ParagraphStart) -> String {
    #[derive(Serialize)]
    #[serde(tag = "type", rename = "paragraph")]
    struct P<'a> {
        channel: u32,
        t_start: f64,
        clock: &'a str,
    }
    serde_json::to_string(&P {
        channel: p.channel,
        t_start: finite64(p.t_start),
        clock: &p.clock,
    })
    .unwrap_or_default()
}

/// One open channel as the page shows it.
#[derive(Serialize)]
struct JsonChannel {
    channel: u32,
    freq_hz: f64,
    wpm: Option<f32>,
}

/// A JSON array with the open channels: `{"channel":0,"freq_hz":600.0,"wpm":20.0}` (`wpm` is
/// `null` while the speed is not known).
pub fn channels_to_json(channels: &[ChannelInfo]) -> String {
    let list: Vec<JsonChannel> = channels
        .iter()
        .map(|c| JsonChannel {
            channel: c.channel,
            freq_hz: finite64(c.freq_hz),
            wpm: c.wpm.filter(|w| w.is_finite()),
        })
        .collect();
    serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::decoder::DecodedChar;
    use cw_core::token::{encode, SPACE};

    fn tok(s: &str) -> u8 {
        encode(s).unwrap()[0]
    }

    #[test]
    fn the_list_of_ordinary_traffic_says_how_long_it_is_and_its_days() {
        let read = |t: &str| cw_lang::ActiveCalls::from_bytes(t.as_bytes()).ok();
        assert_eq!(active_json(None), "null");
        let bare = read("* 1\nK1ABC 2\n");
        let many = cw_engine::ACTIVE_CALLS_FOR_MANY;
        let want = |days: &str| format!(r#"{{"calls":1,"days":{days},"many":{many}}}"#);
        assert_eq!(active_json(bare.as_ref()), want("null"));
        let dated = read("# 1 May to 2 June 2026\n* 1\nK1ABC 2\n");
        assert_eq!(
            active_json(dated.as_ref()),
            want(r#"["2026-05-01","2026-06-02"]"#)
        );
    }

    #[test]
    fn the_turn_of_another_station_has_a_fixed_json_form() {
        assert_eq!(
            turn_json(2, 24.0),
            r#"{"type":"turn","channel":2,"t":24.0}"#
        );
        assert!(serde_json::from_str::<serde_json::Value>(&turn_json(0, f64::NAN)).is_ok());
    }

    #[test]
    fn the_five_event_types_have_a_fixed_json_form() {
        let events = vec![
            EngineEvent::ChannelOpened {
                channel: 0,
                freq_hz: 600.0,
                time_s: 0.0,
            },
            EngineEvent::Char {
                channel: 0,
                ch: DecodedChar::new(tok("C"), 1.5, 0.75),
            },
            EngineEvent::Char {
                channel: 0,
                ch: DecodedChar {
                    alt_token: tok("B"),
                    alt_prob: 0.5,
                    ..DecodedChar::new(SPACE, 2.0, 1.0)
                },
            },
            EngineEvent::Revision {
                channel: 0,
                t_start: 1.0,
                t_end: 3.25,
                raw: "SP9ABC".into(),
                ctx: "SP9A8C".into(),
                alternatives: vec!["SP9AEC".into()],
                raw_tokens: vec![],
                ctx_tokens: vec![],
                ctx_times: vec![],
                second: false,
                apart: false,
            },
            EngineEvent::Error("boom \"x\"".into()),
            EngineEvent::DecoderStopped("model".into()),
            EngineEvent::ChannelClosed {
                channel: 0,
                time_s: 4.0,
            },
        ];
        assert_eq!(
            events_to_json(&events),
            concat!(
                r#"[{"type":"opened","channel":0,"freq_hz":600.0,"time_s":0.0},"#,
                r#"{"type":"char","channel":0,"time_s":1.5,"text":"C","conf":0.75,"alt":null,"alt_prob":0.0},"#,
                r#"{"type":"char","channel":0,"time_s":2.0,"text":" ","conf":1.0,"alt":"B","alt_prob":0.5},"#,
                r#"{"type":"revision","channel":0,"t_start":1.0,"t_end":3.25,"raw":"SP9ABC","ctx":"SP9A8C","alternatives":["SP9AEC"]},"#,
                r#"{"type":"error","message":"boom \"x\""},"#,
                r#"{"type":"decoder_stopped","message":"model"},"#,
                r#"{"type":"closed","channel":0,"time_s":4.0}]"#
            )
        );
    }

    /// The page leaves the letters after the space of a silence as they are, so it has to know that space (T67.23).
    #[test]
    fn a_revision_says_when_its_space_is_that_of_a_silence() {
        let json = |apart: bool| {
            events_to_json(&[EngineEvent::Revision {
                channel: 0,
                t_start: 1.0,
                t_end: 2.0,
                raw: "TU".into(),
                ctx: " TU".into(),
                alternatives: vec![],
                raw_tokens: vec![],
                ctx_tokens: vec![],
                ctx_times: vec![],
                second: false,
                apart,
            }])
        };
        assert!(json(true).ends_with(r#""alternatives":[],"apart":true}]"#));
        assert!(!json(false).contains("apart"));
    }

    #[test]
    fn the_settled_event_has_a_fixed_json_form() {
        let e = EngineEvent::Settled {
            channel: 2,
            t: 18.5,
            late: 1,
        };
        assert_eq!(
            event_to_json(&e).as_deref(),
            Some(r#"{"type":"settled","channel":2,"t":18.5,"late":1}"#)
        );
        let nan = EngineEvent::Settled {
            channel: 0,
            t: f64::NAN,
            late: 0,
        };
        assert_eq!(
            event_to_json(&nan).as_deref(),
            Some(r#"{"type":"settled","channel":0,"t":0.0,"late":0}"#)
        );
    }

    #[test]
    fn a_zone_warning_has_a_fixed_json_form_and_an_empty_one_is_left_out() {
        let w = |zone: u8| cw_engine::ZoneWarning {
            word: 2,
            call: "DL1ABC".into(),
            zone,
            allowed: vec![14],
        };
        let e = EngineEvent::ZoneWarnings {
            channel: 1,
            t_start: 10.0,
            t_end: 12.5,
            text: "S52AB 5NN 15".into(),
            warnings: vec![w(15)],
        };
        assert_eq!(
            event_to_json(&e).as_deref(),
            Some(
                r#"{"type":"zone","channel":1,"t_end":12.5,"warnings":[{"call":"DL1ABC","zone":15,"allowed":[14]}]}"#
            )
        );
        let none = EngineEvent::ZoneWarnings {
            channel: 1,
            t_start: 10.0,
            t_end: 12.5,
            text: String::new(),
            warnings: vec![],
        };
        assert_eq!(event_to_json(&none), None);
        // one warning of the list as its own event (the page draws the sign of each one the card is sure about, RU5-3)
        assert_eq!(
            zone_event_json(1, 12.5, &w(15)),
            r#"{"type":"zone","channel":1,"t_end":12.5,"warnings":[{"call":"DL1ABC","zone":15,"allowed":[14]}]}"#
        );
        assert!(zone_event_json(1, f64::NAN, &w(15)).contains(r#""t_end":0"#));
    }

    #[test]
    fn a_paragraph_has_a_fixed_json_form() {
        let p = crate::paragraphs::ParagraphStart {
            channel: 2,
            t_start: 5.25,
            clock: "12:34:56".into(),
        };
        assert_eq!(
            paragraph_json(&p),
            r#"{"type":"paragraph","channel":2,"t_start":5.25,"clock":"12:34:56"}"#
        );
        assert_eq!(join_objects(&[]), "[]");
        assert_eq!(
            join_objects(&[paragraph_json(&p), "{}".into()]).len(),
            paragraph_json(&p).len() + 5
        );
        assert!(event_to_json(&EngineEvent::RecordingStopped).is_none());
    }

    #[test]
    fn an_alarm_has_a_fixed_json_form() {
        use cw_lang::owncall::OwnCallKind;
        let a = cw_lang::alert::Alert {
            kind: OwnCallKind::Near,
            channel: 1,
            t_start: 3.5,
            t_end: 4.25,
            t_para: 3.0,
            heard: "SP9XY2".into(),
            freq_hz: 612.5,
            utc_unix_s: None,
            utc_para_unix_s: None,
            watched: None,
            quiet: false,
            second: false,
        };
        let plain = r#"{"type":"mycall","kind":"near","channel":1,"t_start":3.5,"t_end":4.25,"t_para":3.0,"heard":"SP9XY2","freq_hz":612.5}"#;
        assert_eq!(mycall_json(&a), plain);
        // one of the second opinion says so
        let second = cw_lang::alert::Alert { second: true, ..a };
        let more = r#","second":true}"#;
        assert_eq!(mycall_json(&second), plain.replace('}', more));
    }

    #[test]
    fn an_alarm_about_a_watched_callsign_names_it() {
        use cw_lang::owncall::OwnCallKind;
        let a = cw_lang::alert::Alert {
            kind: OwnCallKind::Exact,
            channel: 0,
            t_start: 1.0,
            t_end: 2.0,
            t_para: 0.5,
            heard: "3Y0J".into(),
            freq_hz: 700.0,
            utc_unix_s: None,
            utc_para_unix_s: None,
            watched: Some("3Y0J".into()),
            quiet: false,
            second: false,
        };
        assert_eq!(
            mycall_json(&a),
            r#"{"type":"mycall","kind":"exact","channel":0,"t_start":1.0,"t_end":2.0,"t_para":0.5,"heard":"3Y0J","freq_hz":700.0,"watched":"3Y0J"}"#
        );
    }

    #[test]
    fn channels_have_a_fixed_json_form() {
        assert_eq!(channels_to_json(&[]), "[]");
        let list = [
            ChannelInfo {
                channel: 0,
                freq_hz: 601.5,
                wpm: Some(20.0),
                key_silence_s: None,
                snr_db: None,
            },
            ChannelInfo {
                channel: 3,
                freq_hz: 700.0,
                wpm: None,
                key_silence_s: None,
                snr_db: None,
            },
        ];
        assert_eq!(
            channels_to_json(&list),
            r#"[{"channel":0,"freq_hz":601.5,"wpm":20.0},{"channel":3,"freq_hz":700.0,"wpm":null}]"#
        );
    }

    #[test]
    fn other_events_and_non_finite_numbers_are_handled() {
        assert_eq!(events_to_json(&[]), "[]");
        let ev = vec![
            EngineEvent::RecordingStopped,
            EngineEvent::Status {
                stream_time_s: 1.0,
                channels: vec![],
                recording_s: None,
                input_peak_dbfs: -120.0,
            },
            EngineEvent::Char {
                channel: 1,
                ch: DecodedChar::new(tok("E"), f64::NAN, f32::NAN),
            },
        ];
        assert_eq!(
            events_to_json(&ev),
            r#"[{"type":"char","channel":1,"time_s":0.0,"text":"E","conf":0.0,"alt":null,"alt_prob":0.0}]"#
        );
    }
}
