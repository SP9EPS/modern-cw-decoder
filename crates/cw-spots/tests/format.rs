//! `format_spot`, `clean_call`, `clean_node` against the shared vectors in `testdata/spots/`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use cw_spots::{clean_call, clean_node, format_spot, SpotLine};
use serde_json::Value;

fn vectors() -> Value {
    let p = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../testdata/spots/format.json"
    );
    serde_json::from_str(&std::fs::read_to_string(p).expect("vectors")).expect("json")
}

fn spot(v: &Value) -> SpotLine {
    SpotLine {
        call: v["call"].as_str().unwrap_or_default().to_string(),
        rf_hz: v["rf_hz"].as_f64().unwrap_or(f64::NAN),
        snr_db: v["snr_db"].as_f64(),
        wpm: v["wpm"].as_f64(),
        cq: v["cq"].as_bool().unwrap_or(false),
        rtty: false,
    }
}

#[test]
fn every_vector_line_matches_byte_for_byte() {
    let v = vectors();
    let lines = v["lines"].as_array().expect("lines");
    assert!(lines.len() >= 10);
    for c in lines {
        let hhmm = (
            c["hh"].as_u64().unwrap_or(0) as u8,
            c["mm"].as_u64().unwrap_or(0) as u8,
        );
        let got = format_spot(&spot(c), c["node"].as_str().unwrap_or(""), hhmm);
        assert_eq!(got.as_deref(), c["line"].as_str(), "case {c}");
    }
}

#[test]
fn rejected_spots_give_none() {
    let v = vectors();
    for c in v["rejected"].as_array().expect("rejected") {
        assert_eq!(format_spot(&spot(c), "SP0XXX", (1, 2)), None, "case {c}");
    }
    let mut s = spot(&v["lines"][0]);
    for hz in [f64::NAN, f64::INFINITY, -7e6, 0.0] {
        s.rf_hz = hz;
        assert_eq!(format_spot(&s, "SP0XXX", (1, 2)), None);
    }
}

#[test]
fn rounding_to_a_tenth_of_a_khz_goes_up_at_the_half() {
    let mut s = spot(&vectors()["lines"][0]);
    for (hz, want) in [
        (7_003_949.0, "7003.9"),
        (7_003_950.0, "7004.0"),
        (7_003_999.0, "7004.0"),
        (14_074_049.9, "14074.0"),
        (999_949.0, "999.9"),
    ] {
        s.rf_hz = hz;
        let line = format_spot(&s, "SP0XXX", (0, 0)).expect("line");
        assert!(line.contains(&format!(" {want} ")), "{hz}: {line}");
    }
}

#[test]
fn columns_do_not_move_with_the_band() {
    let mut s = spot(&vectors()["lines"][0]);
    let pos = |hz: f64, s: &mut SpotLine| {
        s.rf_hz = hz;
        let l = format_spot(s, "SP0XXX", (0, 0)).expect("line");
        (
            l.find("W1AW").expect("call"),
            l.find("0000Z").expect("time"),
            l.len(),
        )
    };
    assert_eq!(pos(1_830_000.0, &mut s), pos(7_003_000.0, &mut s));
    assert_eq!(pos(7_003_000.0, &mut s), pos(28_010_000.0, &mut s));
    assert_eq!(pos(28_010_000.0, &mut s), pos(50_105_000.0, &mut s));
}

#[test]
fn calls_of_three_and_fifteen_characters_and_slashes() {
    for call in ["AB1", "K1ABC/P", "EA8/DL1ABC", "VP8/G3ABCDE12"] {
        assert_eq!(clean_call(call).as_deref(), Some(call), "{call}");
    }
    assert_eq!(clean_call("w1aw").as_deref(), Some("W1AW"));
    let fifteen = "VP8/G3ABCDEF12A";
    assert_eq!(fifteen.len(), 15);
    assert_eq!(clean_call(fifteen).as_deref(), Some(fifteen));
    assert_eq!(clean_call("VP8/G3ABCDEF12AB"), None);
    for bad in [
        "",
        "AB",
        "1234",
        "ABCD",
        "W1 AW",
        "W1AW\n",
        "W1AW\r\nDX de",
        "W1-AW",
        "W1AŁ",
        "W1A\0",
    ] {
        assert_eq!(clean_call(bad), None, "{bad:?}");
    }
}

#[test]
fn node_names_are_cleaned_and_the_skimmer_suffix_is_not_doubled() {
    assert_eq!(clean_node("sp0xxx").as_deref(), Some("SP0XXX"));
    assert_eq!(clean_node("SP0XXX-#").as_deref(), Some("SP0XXX"));
    assert_eq!(clean_node("SP0XXX-").as_deref(), Some("SP0XXX"));
    for bad in ["", "-#", "BAD NODE", "A\r\nB", "ABCDEFGHIJKLMNOP", "ŁÓDŹ"] {
        assert_eq!(clean_node(bad), None, "{bad:?}");
    }
    let mut s = spot(&vectors()["lines"][0]);
    s.call = "W1AW".into();
    let l = format_spot(&s, "bad node\r\n", (0, 0)).expect("line");
    assert!(l.starts_with("DX de NOCALL-#:"), "{l}");
}

#[test]
fn comment_parts_are_left_out_without_a_value_and_clamped() {
    let mut s = spot(&vectors()["lines"][0]);
    s.snr_db = None;
    s.wpm = None;
    s.cq = false;
    let l = format_spot(&s, "N", (0, 0)).expect("line");
    assert!(l.contains("  CW   "), "{l}");
    assert!(
        !l.contains("dB") && !l.contains("WPM") && !l.contains("CQ"),
        "{l}"
    );
    s.snr_db = Some(f64::NAN);
    s.wpm = Some(f64::INFINITY);
    assert_eq!(format_spot(&s, "N", (0, 0)).as_deref(), Some(l.as_str()));
    s.snr_db = Some(-40.0);
    assert!(format_spot(&s, "N", (0, 0))
        .expect("line")
        .contains("CW    0 dB"));
    s.snr_db = Some(500.0);
    assert!(format_spot(&s, "N", (0, 0))
        .expect("line")
        .contains(" 99 dB"));
    s.wpm = Some(3.0);
    assert!(!format_spot(&s, "N", (0, 0)).expect("line").contains("WPM"));
    s.wpm = Some(99.4);
    assert!(format_spot(&s, "N", (0, 0))
        .expect("line")
        .contains(" 99 WPM"));
    s.wpm = Some(100.0);
    assert!(!format_spot(&s, "N", (0, 0)).expect("line").contains("WPM"));
}

#[test]
fn every_line_is_printable_ascii_ending_in_crlf_and_the_time_is_clamped() {
    let mut s = spot(&vectors()["lines"][0]);
    let l = format_spot(&s, "SP0XXX", (99, 99)).expect("line");
    assert!(l.ends_with("2359Z\r\n"), "{l}");
    for (hz, call) in [
        (7.003e6, "W1AW"),
        (1.83e6, "VP8/G3ABCDEF12A"),
        (5.9e7, "AB1"),
    ] {
        s.rf_hz = hz;
        s.call = call.into();
        let l = format_spot(&s, "SP0XXX", (12, 34)).expect("line");
        let body = l.strip_suffix("\r\n").expect("crlf");
        assert!(body.bytes().all(|b| (0x20..0x7f).contains(&b)), "{l:?}");
        assert!(l.starts_with("DX de ") && body.ends_with('Z'), "{l:?}");
    }
}

#[test]
fn a_unix_time_gives_the_utc_hour_and_minute_of_the_line() {
    let l = cw_spots::SpotLine {
        call: "W1AW".into(),
        rf_hz: 7_003_000.0,
        snr_db: Some(20.0),
        wpm: Some(25.0),
        cq: true,
        rtty: false,
    };
    // 2026-11-28T12:34:56Z
    let line =
        cw_spots::format_spot_unix(&l, "SP0XXX", 1_795_867_200.0 + 34.0 * 60.0 + 56.0).unwrap();
    assert!(line.ends_with("1234Z\r\n"), "{line}");
    assert!(line.starts_with("DX de SP0XXX-#:"));
    // a time that is not a number is midnight, not a panic
    let line = cw_spots::format_spot_unix(&l, "SP0XXX", f64::NAN).unwrap();
    assert!(line.ends_with("0000Z\r\n"), "{line}");
}

#[test]
fn an_rtty_spot_says_rtty_and_has_no_speed() {
    let l = cw_spots::SpotLine {
        call: "W1AW".into(),
        rf_hz: 14_083_000.0,
        snr_db: Some(20.0),
        wpm: Some(25.0),
        cq: true,
        rtty: true,
    };
    let line = cw_spots::format_spot(&l, "SP0XXX", (12, 34)).unwrap();
    assert!(
        line.contains("RTTY") && line.contains("20 dB  CQ"),
        "{line}"
    );
    assert!(!line.contains("WPM") && !line.contains("CW"), "{line}");
}
